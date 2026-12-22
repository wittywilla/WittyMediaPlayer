# ffmpeg-sys-next 9.1.1, with bindgen restricted to FFmpeg's API

This is `ffmpeg-sys-next` 9.1.1 from crates.io, byte for byte, with `.cargo_vcs_info.json` and the registry's
`.cargo-ok` marker removed and two changes in `build.rs`: the bindgen allowlists, and the rerun triggers. The workspace uses it through
`[patch.crates-io]` in the root `Cargo.toml`.

## Why the fork exists

Upstream runs bindgen over FFmpeg's headers with no allowlist, so it also generates everything the system and
compiler headers declare. On `x86_64-pc-windows-gnu` with MSYS2's clang, that includes clang's AMX intrinsics
types (`__tile1024i_str`), which bindgen emits as a struct that is both `packed` and `align(64)`. Rust rejects
it (E0587, and E0080 in bindgen's layout test), so the crate does not build. `build.rs` offers no hook to
restrict bindgen, and `BINDGEN_EXTRA_CLANG_ARGS` can only work around one header set at a time.

Allowlisting FFmpeg's own API means bindgen emits only FFmpeg's functions, types and macros, plus the types
they depend on. Intrinsics and unrelated system declarations are never generated, which also makes the
bindings smaller.

Second change: upstream's `build.rs` only reruns when `FFMPEG_DIR` changes, so a cached build kept bindings
generated from an older FFmpeg after FFmpeg was replaced. The patch adds `cargo:rerun-if-env-changed` for the
variables that locate FFmpeg (`FFMPEG_DIR`, `FFMPEG_PKG_CONFIG_PATH`, `PKG_CONFIG_PATH`, `PKG_CONFIG_SYSROOT_DIR`,
`PKG_CONFIG_ALLOW_CROSS`, `VCPKG_ROOT`, `SYSROOT`) and `cargo:rerun-if-changed` for `libavcodec/version.h` and
`libavutil/version.h` in each include directory it resolves.

Third change, for cross builds against a prebuilt FFmpeg (iPhone, iPad, Apple TV, Android, FreeBSD, Windows on
ARM, made by `scripts/setup-toolchain-cross.sh`): upstream only looks for a sysroot when it builds FFmpeg itself
(the `build` feature), so bindgen read the build machine's own C headers for another system. `find_sysroot` now
uses `$SYSROOT`, and Xcode's SDK for iOS and tvOS, for any cross build; the NDK lookup still needs `build`. And a
static FFmpeg from `FFMPEG_DIR` (iOS and tvOS) also links what its own `lib/pkgconfig/*.pc` list as
`Libs.private` or, for a static-only build, `Libs` (zlib, the encoders' libraries, frameworks), read by `link_private_libraries` without pkg-config.
There FFmpeg's own libraries are linked `static:-bundle`, so a static library of an app (for relinking under the
LGPL) doesn't carry FFmpeg inside it.

Fourth change: the Vulkan stub (`hwcontext_stubs/vulkan/vulkan.h`) checks that `VkPhysicalDeviceFeatures2` is 240
bytes, which is only so with 64-bit pointers; 32-bit Android's is 228, and the check knows both.

## The patch

Unified diff against upstream 9.1.1:

```diff
--- a/build.rs
+++ b/build.rs
@@ -1629,6 +1629,23 @@
     println!("cargo:rerun-if-changed=hwcontext_stubs/va/va.h");
     println!("cargo:rerun-if-changed=hwcontext_stubs/mfxvideo.h");
     println!("cargo:rerun-if-changed=hwcontext_stubs/mfx/mfxvideo.h");
+    // WITTY PATCH (see PATCH.md): generate the bindings again when FFmpeg changes.
+    for var in [
+        "FFMPEG_DIR",
+        "FFMPEG_PKG_CONFIG_PATH",
+        "PKG_CONFIG_PATH",
+        "PKG_CONFIG_SYSROOT_DIR",
+        "PKG_CONFIG_ALLOW_CROSS",
+        "VCPKG_ROOT",
+        "SYSROOT",
+    ] {
+        println!("cargo:rerun-if-env-changed={var}");
+    }
+    for dir in &include_paths {
+        for header in ["libavcodec/version.h", "libavutil/version.h"] {
+            println!("cargo:rerun-if-changed={}", dir.join(header).display());
+        }
+    }
 
     // SDK shims (vulkan/, VideoToolbox/, va/, mfxvideo.h) used by hwcontext_wrapper.h.
     let hwcontext_stub_dir = format!(
@@ -1732,6 +1749,12 @@
         .blocklist_function("y0l")
         .blocklist_function("y1l")
         .blocklist_function("ynl")
+        // WITTY PATCH (see PATCH.md): generate FFmpeg's own API only, plus whatever it depends on.
+        // Without this bindgen also emits the system and compiler headers' intrinsics and types, and
+        // clang's AMX types on x86_64-pc-windows-gnu are a struct Rust rejects.
+        .allowlist_function("(av|avcodec|avformat|avutil|avio|avfilter|avdevice|swr|sws|swscale|swresample|postproc|pp)_.*")
+        .allowlist_type("(AV|Swr|Sws|RcOverride|FF|AVIO|URL).*")
+        .allowlist_var("(AV|FF|LIBAV|LIBSW|LIBPOSTPROC|SWS|SWR|AVERROR|AVIO|AVSEEK|AVFMT|AVFILTER|URL_PROTOCOL|SLICE_FLAG|E[A-Z0-9]+).*")
         .opaque_type("__mingw_ldbl_type_t")
         .default_enum_style(bindgen::EnumVariation::Rust {
             non_exhaustive: env::var("CARGO_FEATURE_NON_EXHAUSTIVE_ENUMS").is_ok(),
```

The `E[A-Z0-9]+` alternative in the variable list is for the `errno` constants (`EAGAIN`, `EINVAL`, ...) that
`ffmpeg-next` reads from the bindings; FFmpeg's `error.h` pulls them in.

## How to rebase it

1. Download the new release: `cargo download` or unpack `~/.cargo/registry/src/*/ffmpeg-sys-next-<new>/`.
2. Replace this directory's files with it, except `PATCH.md`; delete `.cargo_vcs_info.json` and `.cargo-ok`.
3. Re-apply the hunks above in `build.rs`, and the third change (`find_sysroot`, `link_private_libraries`) (the allowlists go after the last `.blocklist_function(...)` line,
   before `.opaque_type`; the rerun lines after the last `rerun-if-changed`). Update the line numbers here.
4. Bump the version the `[patch.crates-io]` entry matches (it matches by version), refresh `Cargo.lock` so the
   package has no `source` line, and build `wmp-media` on every platform.
5. If `ffmpeg-next` starts using a name the allowlist misses, the error is a missing item in `ffi::`: widen the
   matching pattern.

## When to drop it

Drop this fork once upstream `ffmpeg-sys-next` restricts bindgen to FFmpeg's API. The upstream change is drafted
as a pull request; delete `vendor/`, the `[patch.crates-io]` entry and the `exclude = ["vendor"]` line then.
