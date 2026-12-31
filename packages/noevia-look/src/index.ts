// @noevia/look — strictly React-free public barrel.
export { NoeviaDots, MOTION, LIGHT, COUNT, MAX_TASKS, SWARM, TAIL } from './dots/engine';
export type { Colours, Rect, GlassBox, TaskItem, TaskState } from './dots/engine';

export { PICTURES, PICTURE, HORIZON, FIELD, SAT, RING, MOON_LINE, ringAt, moonPicture, sound, clamp, rng, hill } from './dots/pictures';
export type { SceneName, Picture, Dot } from './dots/pictures';

export { arrange, steerTask, taskSpot, colourOf, PLANET_SKY, ROOM, EDGE, BURST, ARRIVE_FLOW, DONE_FLOW } from './dots/lights';
export type { TaskLight, DotColour, SkyBox, DotTargets } from './dots/lights';

export { drawGlow } from './dots/glow';
export type { GlowSpec } from './dots/glow';

export { dustColour, tooLow, luminance, contrast, mix } from './dots/dust';
export type { Ground } from './dots/dust';

export { collectGlass } from './dots/glass';
export type { GlassSelectors } from './dots/glass';

export { Words, measure, measure as measureWords } from './dots/words';
export type { Box } from './dots/words';

export { listenFinger } from './dots/finger';
export type { FingerPoint } from './dots/finger';

export { moonPhase, litMoon } from './dots/moon';

export { share, sky, start, pictureHeight, freeTop } from './dots/room';

export { counted, fresh } from './dots/count';
export type { Counted } from './dots/count';

export { toPlaces, fromImage, computeBlocksData, pictureFromBlocksData, fromBlocks } from './dots/draw-scene';
export type { BlocksPoint, BlocksData } from './dots/draw-scene';

export {
  ACTION_KINDS,
  ACTION_STATES,
  ACTION_STALE_MS,
  isKnownActionKind,
  isActionState,
  isActionStale,
  isSafeWho,
  sanitizeActionEvent,
  shouldAcceptEvent,
} from './action/events';
export type { ActionKind, ActionState, ActionEvent } from './action/events';

export { ACTION_SCENES, sceneForAction, sceneForStep } from './action/map';
export type { Behind } from './action/map';

export { SHOWN_MS, BETWEEN_MS, QUIET_PICS, createHoldState, holdDelayMs, stepHold } from './action/hold';
export type { HoldState } from './action/hold';

export { EMPTY_TASK_LIGHTS, getTaskLights, setTaskLights, subscribeTaskLights, resetTaskLights } from './lights-store';
export type { TaskLightsSnapshot } from './lights-store';

export { ALIVE, hasApprovalGuard, isDiaryHash, isReducedMotion, diffTaskWashes, washDelayMs } from './alive/motion';
export type { WashState, ActiveWash } from './alive/motion';

export { keyOf, keyedElements, snapshotBoxes, glideTo } from './alive/glide';
export type { RectBox, GlideStats } from './alive/glide';

export { MORPH_MAX_AGE_MS, taskIdFromHash, captureMorph, applyMorph } from './alive/task-morph';
export type { PendingMorph } from './alive/task-morph';

export { levelFor, dotsOf, logoInside } from './logo/logo';
export type { LogoLights } from './logo/logo';
