// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors
//! Every WGSL shader under `shaders/` must parse and validate with naga, the compiler wgpu
//! uses, so a typo is caught here and not when a window opens on someone's graphics card.
//! `quad.wgsl` is the shared vertex stage: every other file is checked joined behind it, the
//! way the window builds its modules.

use naga::valid::{Capabilities, ValidationFlags, Validator};

fn check(name: &str, source: &str) {
    let module = naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
    Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    assert!(!module.entry_points.is_empty(), "{name} has no entry point");
}

#[test]
fn every_shader_validates() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("shaders");
    let quad = std::fs::read_to_string(dir.join("quad.wgsl")).expect("quad.wgsl");
    check("quad.wgsl", &quad);
    let mut seen = 1;
    for entry in std::fs::read_dir(&dir).expect("shaders folder") {
        let path = entry.expect("entry").path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.extension().and_then(|e| e.to_str()) != Some("wgsl") || name == "quad.wgsl" {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("shader source");
        check(&name, &format!("{quad}\n{source}"));
        seen += 1;
    }
    assert!(
        seen >= 3,
        "expected the quad, video and overlay shaders, found {seen}"
    );
}

#[test]
fn built_in_modules_validate() {
    check("video_module", &wmp_core::shaders::video_module());
    check("overlay_module", &wmp_core::shaders::overlay_module());
}
