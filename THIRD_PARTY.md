# Third-party components

Shelf Reader's original application code is MIT licensed. Dependencies retain their own licenses; vendored Rust packages include their original license files.

- Rust, Axum, Tokio, egui/eframe, rusqlite and many supporting crates: MIT/Apache-2.0 or the licenses included in each package.
- SQLite: public domain.
- Kokoro-82M model: Apache-2.0. Models and voice styles are downloaded from the upstream Kokoro ONNX release; they are not fabricated or bundled as sample app data.
- kokoro-onnx: MIT.
- ONNX Runtime: MIT.
- Piper: GPL-3.0; separately running local speech engine. Piper voice models have individual model cards/licenses at the upstream voice repository; check those before redistributing model files.
- eSpeak NG and phonemizer: GPL-family licenses as distributed by their projects.
- Calibre: GPL-3.0; used as an external ebook-conversion program.
- FFmpeg: license depends on build configuration; used as an external audio conversion/export program.
- Poppler: GPL-family licenses; used as the external PDF text-extraction program.
- System fonts are loaded from the host and are not redistributed.

All artwork in the Shelf Reader interface is drawn from simple original vector shapes. Book covers and text are read from the user's own library.
