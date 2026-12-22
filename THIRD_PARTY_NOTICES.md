# Third-party notices

## notecraft-ocr-lab (MIT or Apache-2.0)

The `muninn-ocr` crate adapts the engine-trait, line-and-box result,
content-hash cache invalidation, atomic-write, ocrs wrapper and model
catalog ideas from
[notecraft-ocr-lab](https://github.com/AlienTechSoftware/notecraft-ocr-lab)
(`crates/ocr` and `tools/ocr-lab/src/models.rs`), copyright its authors,
dual-licensed MIT or Apache-2.0. See `crates/muninn-ocr/NOTICE.md`.
Muninn keeps derived text in the app state home rather than beside each
picture.

## PDF page images (MIT or Apache-2.0)

Scanned PDF import uses `lopdf` (MIT) to extract a page that is a single
embedded image, `hayro` (MIT or Apache-2.0) to render other pages, and
`pdf-inspector` (MIT) to keep text pages of a mixed PDF. None of these
makes a network call. MuPDF and PDFium are not used.

## ocrs model weights (CC BY-SA 4.0)

The official ocrs detection and recognition models (`text-detection.onnx`,
`text-recognition.onnx`) are licensed under Creative Commons
Attribution-ShareAlike 4.0 International. Creator: Robert Knight. Source:
https://github.com/robertknight/ocrs. License:
https://creativecommons.org/licenses/by-sa/4.0/. The full license text is
in `crates/muninn-ocr/LICENSE-CC-BY-SA-4.0.txt`. Muninn does not bundle
the weights. Settings › Editor shows the same credit beside Download OCR
models, which fetches them only when you press that button. The ocrs and rten crates are MIT or
Apache-2.0 and do not relicense the weights.

## PP-OCRv5 model weights (Apache-2.0)

The optional `paddle-onnx` engine in `muninn-ocr` runs the official
PP-OCRv5 mobile detection and recognition ONNX models published by
PaddlePaddle. The weights are licensed Apache-2.0. Sources:
https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx and
https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_rec_onnx. Muninn does
not bundle the weights. See `crates/muninn-ocr/NOTICE.md`.

notes-app-research and Ente informed the OCR design only. No code from
those projects is included.

Muninn embeds third-party assets through its Rune dependency. These files ship
in the binary only when the `rune-kit` `math` feature is enabled (as it is for
the desktop, web and Android hosts): the deflated `ratex-math.wasm` module and
the deflated KaTeX font pack behind inline and display math. The fonts are not
linked as crates, so they are not covered by `deny.toml`; their notices are
reproduced here in full.

## KaTeX fonts (SIL Open Font License 1.1)

The KaTeX font files carry reserved names beginning `KaTeX_`. They are used
unmodified inside the embedded font pack.

```text
KaTeX font files (KaTeX_*.ttf)
================================

These TrueType fonts are taken from the KaTeX project:
  https://github.com/KaTeX/KaTeX

They are licensed under the SIL Open Font License, Version 1.1. The full
license text is in OFL.txt in this directory.

KaTeX's own MIT license applies to its software, not to the font binaries;
font licensing follows OFL as described in KaTeX's documentation and
upstream repository.

```



```text
SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
-----------------------------------------------------------

PREAMBLE
The goals of the Open Font License (OFL) are to stimulate worldwide
development of collaborative font projects, to support the font creation
efforts of academic and linguistic communities, and to provide a free and
open framework in which fonts may be shared and improved in partnership
with others.

The OFL allows the licensed fonts to be used, studied, modified and
redistributed freely as long as they are not sold by themselves. The
fonts, including any derivative works, can be bundled, embedded, 
redistributed and/or sold with any software provided that any reserved
names are not used by derivative works. The fonts and derivatives,
however, cannot be released under any other type of license. The
requirement for fonts to remain under this license does not apply
to any document created using the fonts or their derivatives.

DEFINITIONS
"Font Software" refers to the set of files released by the Copyright
Holder(s) under this license and clearly marked as such. This may
include source files, build scripts and documentation.

"Reserved Font Name" refers to any names specified as such after the
copyright statement(s).

"Original Version" refers to the collection of Font Software components as
distributed by the Copyright Holder(s).

"Modified Version" refers to any derivative made by adding to, deleting,
or substituting -- in part or in whole -- any of the components of the
Original Version, by changing formats or by porting the Font Software to a
new environment.

"Author" refers to any designer, engineer, programmer, technical
writer or other person who contributed to the Font Software.

PERMISSION & CONDITIONS
Permission is hereby granted, free of charge, to any person obtaining
a copy of the Font Software, to use, study, copy, merge, embed, modify,
redistribute, and sell modified and unmodified copies of the Font
Software, subject to the following conditions:

1) Neither the Font Software nor any of its individual components,
in Original or Modified Versions, may be sold by itself.

2) Original or Modified Versions of the Font Software may be bundled,
redistributed and/or sold with any software, provided that each copy
contains the above copyright notice and this license. These can be
included either as stand-alone text files, human-readable headers or
in the appropriate machine-readable metadata fields within text or
binary files as long as those fields can be easily viewed by the user.

3) No Modified Version of the Font Software may use the Reserved Font
Name(s) unless explicit written permission is granted by the corresponding
Copyright Holder. This restriction only applies to the primary font name as
presented to the users.

4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
Software shall not be used to promote, endorse or advertise any
Modified Version, except to acknowledge the contribution(s) of the
Copyright Holder(s) and the Author(s) or with their explicit written
permission.

5) The Font Software, modified or unmodified, in part or in whole,
must be distributed entirely under this license, and must not be
distributed under any other license. The requirement for fonts to
remain under this license does not apply to any document created
using the Font Software.

TERMINATION
This license becomes null and void if any of the above conditions are
not met.

DISCLAIMER
THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
OTHER DEALINGS IN THE FONT SOFTWARE.
```
