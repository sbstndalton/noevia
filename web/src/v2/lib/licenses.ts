// The open-source notices shown in Settings > About. Names and licences are facts, not interface words, so they are not translated. The full text of the MIT
// licence of T3 Code is kept as given there: the grouped Settings layout follows the layout of its Settings screens, used under that licence.
export interface Notice { name: string; license: string; holder: string }

export const NOTICES: readonly Notice[] = [
  { name: 'React', license: 'MIT', holder: 'Meta Platforms, Inc. and affiliates' },
  { name: 'Radix UI', license: 'MIT', holder: 'WorkOS' },
  { name: 'Tailwind CSS', license: 'MIT', holder: 'Tailwind Labs, Inc.' },
  { name: 'Lucide', license: 'ISC', holder: 'Lucide Contributors' },
  { name: 'Vaul', license: 'MIT', holder: 'Emil Kowalski' },
  { name: 'KaTeX', license: 'MIT', holder: 'Khan Academy and other contributors' },
  { name: 'Onest', license: 'OFL-1.1', holder: 'The Onest Project Authors' },
  { name: 'Kodchasan', license: 'OFL-1.1', holder: 'The Kodchasan Project Authors' },
  { name: 'SUSE and SUSE Mono', license: 'OFL-1.1', holder: 'The SUSE Project Authors' },
  { name: 'xterm.js', license: 'MIT', holder: 'The xterm.js authors' },
  { name: 'noVNC', license: 'MPL-2.0', holder: 'The noVNC authors' },
  { name: 'SimpleWebAuthn', license: 'MIT', holder: 'Matthew Miller' },
  { name: 'react-resizable-panels', license: 'MIT', holder: 'Brian Vaughn' },
  { name: 'class-variance-authority', license: 'Apache-2.0', holder: 'Joe Bell' },
  { name: 'clsx', license: 'MIT', holder: 'Luke Edwards' },
  { name: 'tailwind-merge', license: 'MIT', holder: 'Dany Castillo' },
  { name: 'd3-force', license: 'ISC', holder: 'Mike Bostock' },
  { name: 'd3-zoom', license: 'ISC', holder: 'Mike Bostock' },
  { name: 'd3-dispatch, d3-quadtree, d3-timer, d3-color, d3-drag, d3-interpolate, d3-selection, d3-transition', license: 'ISC', holder: 'Mike Bostock' },
  { name: 'd3-ease', license: 'BSD-3-Clause', holder: 'Mike Bostock; Robert Penner' },
];

export const D3_EASE_BSD_TEXT = `BSD-3-Clause License

Copyright 2010-2021 Mike Bostock
Copyright 2001 Robert Penner
All rights reserved.

Redistribution and use in source and binary forms, with or without modification,
are permitted provided that the following conditions are met:

* Redistributions of source code must retain the above copyright notice, this
  list of conditions and the following disclaimer.

* Redistributions in binary form must reproduce the above copyright notice,
  this list of conditions and the following disclaimer in the documentation
  and/or other materials provided with the distribution.

* Neither the name of the author nor the names of contributors may be used to
  endorse or promote products derived from this software without specific prior
  written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR
ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON
ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.`;

export const T3_NOTICE = { name: 'T3 Code', license: 'MIT', holder: 'T3 Tools Inc.', year: '2026' };

export const T3_MIT_TEXT = `MIT License

Copyright (c) 2026 T3 Tools Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.`;
