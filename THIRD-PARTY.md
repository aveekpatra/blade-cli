# Third-party work

Blade's zooms and transitions follow ideas and math from two open source screen recorders. No code was copied as is; the parts below were rewritten in Rust and Swift for Blade's model.

## Reframed

https://github.com/jkuri/Reframed. MIT License, Copyright (c) 2026 Jan Kuri.

Used: the camera as a rectangle of the picture moved edge by edge between keyframes, rectangles kept inside the picture, and drawing the picture into a padded, rounded, shadowed frame over a background.

## Screenize

https://github.com/syi0808/screenize. Apache License 2.0, Copyright 2026 Yein Sung.

Used: the critically damped spring as the camera's easing, and the crop-and-scale zoom with Core Image.

## MIT License (Reframed)

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

## Apache License 2.0 (Screenize)

Licensed under the Apache License, Version 2.0. You may obtain a copy of the License at https://www.apache.org/licenses/LICENSE-2.0. Unless required by applicable law or agreed to in writing, software distributed under the License is distributed on an "AS IS" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
