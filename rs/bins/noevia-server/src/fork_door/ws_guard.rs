//! Minimal property-only RFC 6455 frame-header guard.
//!
//! Enforces transport properties without inspecting or parsing payload content:
//! - Rejects binary data frames (opcode `0x2`).
//! - Rejects reserved opcodes (`0x3..=0x7`, `0xB..=0xF`) and non-zero RSV bits.
//! - Rejects fragmented control frames and control frames longer than 125 bytes.
//! - Rejects frames whose declared payload length exceeds `max_frame_bytes`.
//! - Optionally requires masked frames (RFC 6455 §5.1, client -> server).
//!
//! Payload bytes themselves are forwarded unread.

/// Why a WebSocket frame header was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    BinaryFrame,
    FrameTooLarge,
    ReservedBits,
    ReservedOpcode,
    BadControlFrame,
    MissingMask,
}

impl FrameError {
    pub fn word(self) -> &'static str {
        match self {
            FrameError::BinaryFrame => "ws_binary_frame",
            FrameError::FrameTooLarge => "ws_frame_too_large",
            FrameError::ReservedBits => "ws_reserved_bits",
            FrameError::ReservedOpcode => "ws_reserved_opcode",
            FrameError::BadControlFrame => "ws_bad_control_frame",
            FrameError::MissingMask => "ws_missing_mask",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    NeedFirst,
    NeedSecond {
        fin: bool,
        opcode: u8,
    },
    NeedLen {
        masked: bool,
        remaining: u8,
        acc: u64,
    },
    NeedMask {
        payload_len: u64,
        remaining: u8,
    },
    InPayload {
        remaining: u64,
    },
}

/// Stateful byte-stream scanner for one direction of a WebSocket connection.
pub struct WsFrameGuard {
    state: State,
    max_frame_bytes: u64,
    require_mask: bool,
    reject_binary: bool,
    /// Tracks whether a fragmented data message is currently open (prevents opcode spoofing).
    in_fragment: bool,
}

impl WsFrameGuard {
    pub fn new(max_frame_bytes: u64, require_mask: bool, reject_binary: bool) -> Self {
        Self {
            state: State::NeedFirst,
            max_frame_bytes,
            require_mask,
            reject_binary,
            in_fragment: false,
        }
    }

    /// Inspects a chunk of raw bytes on the wire without copying or decoding payloads.
    pub fn feed(&mut self, data: &[u8]) -> Result<(), FrameError> {
        let mut i = 0usize;
        while let Some(&b) = data.get(i) {
            match self.state {
                State::NeedFirst => {
                    if b & 0x70 != 0 {
                        return Err(FrameError::ReservedBits);
                    }
                    let fin = (b & 0x80) != 0;
                    let opcode = b & 0x0f;
                    match opcode {
                        0x0 => {
                            if !self.in_fragment {
                                return Err(FrameError::ReservedOpcode);
                            }
                        }
                        0x1 => {
                            if self.in_fragment {
                                return Err(FrameError::ReservedOpcode);
                            }
                            if !fin {
                                self.in_fragment = true;
                            }
                        }
                        0x2 => {
                            if self.reject_binary {
                                return Err(FrameError::BinaryFrame);
                            }
                            if self.in_fragment {
                                return Err(FrameError::ReservedOpcode);
                            }
                            if !fin {
                                self.in_fragment = true;
                            }
                        }
                        0x8..=0xA => {
                            if !fin {
                                return Err(FrameError::BadControlFrame);
                            }
                        }
                        _ => return Err(FrameError::ReservedOpcode),
                    }
                    if opcode == 0x0 && fin {
                        self.in_fragment = false;
                    }
                    self.state = State::NeedSecond { fin, opcode };
                    i += 1;
                }
                State::NeedSecond { fin: _, opcode } => {
                    let masked = (b & 0x80) != 0;
                    if self.require_mask && !masked {
                        return Err(FrameError::MissingMask);
                    }
                    let code = b & 0x7f;
                    let is_control = opcode >= 0x8;
                    match code {
                        0..=125 => {
                            let len = u64::from(code);
                            self.finish_length(masked, len)?;
                        }
                        126 => {
                            if is_control {
                                return Err(FrameError::BadControlFrame);
                            }
                            self.state = State::NeedLen {
                                masked,
                                remaining: 2,
                                acc: 0,
                            };
                        }
                        127 => {
                            if is_control {
                                return Err(FrameError::BadControlFrame);
                            }
                            self.state = State::NeedLen {
                                masked,
                                remaining: 8,
                                acc: 0,
                            };
                        }
                        _ => return Err(FrameError::FrameTooLarge),
                    }
                    i += 1;
                }
                State::NeedLen {
                    masked,
                    remaining,
                    acc,
                } => {
                    let next_acc = (acc << 8) | u64::from(b);
                    let next_rem = remaining.saturating_sub(1);
                    if next_rem == 0 {
                        // RFC 6455 §5.2: most significant bit of 64-bit length must be 0.
                        if (next_acc & (1u64 << 63)) != 0 {
                            return Err(FrameError::FrameTooLarge);
                        }
                        self.finish_length(masked, next_acc)?;
                    } else {
                        self.state = State::NeedLen {
                            masked,
                            remaining: next_rem,
                            acc: next_acc,
                        };
                    }
                    i += 1;
                }
                State::NeedMask {
                    payload_len,
                    remaining,
                } => {
                    let avail = (data.len() - i) as u64;
                    let rem = u64::from(remaining);
                    if avail >= rem {
                        i += rem as usize;
                        self.state = if payload_len == 0 {
                            State::NeedFirst
                        } else {
                            State::InPayload {
                                remaining: payload_len,
                            }
                        };
                    } else {
                        i = data.len();
                        self.state = State::NeedMask {
                            payload_len,
                            remaining: (rem - avail) as u8,
                        };
                    }
                }
                State::InPayload { remaining } => {
                    let avail = (data.len() - i) as u64;
                    if avail >= remaining {
                        i += remaining as usize;
                        self.state = State::NeedFirst;
                    } else {
                        i = data.len();
                        self.state = State::InPayload {
                            remaining: remaining - avail,
                        };
                    }
                }
            }
        }
        Ok(())
    }

    fn finish_length(&mut self, masked: bool, len: u64) -> Result<(), FrameError> {
        if len > self.max_frame_bytes {
            return Err(FrameError::FrameTooLarge);
        }
        self.state = if masked {
            State::NeedMask {
                payload_len: len,
                remaining: 4,
            }
        } else if len == 0 {
            State::NeedFirst
        } else {
            State::InPayload { remaining: len }
        };
        Ok(())
    }
}
