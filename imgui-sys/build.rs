#![allow(dead_code)]

const DEFINES: &[(&str, Option<&str>)] = &[
    // Rust `char` is a unicode scalar value, e.g. 32 bits.
    ("IMGUI_USE_WCHAR32", None),
    // Disabled due to linking issues
    ("CIMGUI_NO_EXPORT", None),
    ("IMGUI_DISABLE_WIN32_FUNCTIONS", None),
    ("IMGUI_DISABLE_OSX_FUNCTIONS", None),
];

#[cfg(feature = "freetype")]
fn find_freetype() -> Vec<impl AsRef<std::path::Path>> {
    #[cfg(not(feature = "use-vcpkg"))]
    match pkg_config::Config::new().find("freetype2") {
        Ok(freetype) => freetype.include_paths,
        Err(err) => panic!("cannot find freetype: {}", err),
    }
    #[cfg(feature = "use-vcpkg")]
    match vcpkg::find_package("freetype") {
        Ok(freetype) => freetype.include_paths,
        Err(err) => panic!("cannot find freetype: {}", err),
    }
}

/// `wasm32-unknown-unknown` has no C standard library, which Dear ImGui needs (`vsnprintf`,
/// `sscanf`, `qsort`, `strtod`, the math functions, ...). We borrow wasi-libc from the WASI SDK.
///
/// The sysroot is found through `WASI_SYSROOT`, then `WASI_SDK_PATH`, then `/opt/wasi-sdk`.
fn configure_wasm32_unknown_unknown(build: &mut cc::Build) {
    use std::path::PathBuf;

    // any `rerun-if` line turns off cargo's default of rerunning when anything in the package
    // changes, so ask for that back explicitly.
    println!("cargo:rerun-if-changed=.");
    println!("cargo:rerun-if-env-changed=WASI_SYSROOT");
    println!("cargo:rerun-if-env-changed=WASI_SDK_PATH");

    let sysroot = std::env::var_os("WASI_SYSROOT")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("WASI_SDK_PATH")
                .map(|sdk| PathBuf::from(sdk).join("share/wasi-sysroot"))
        })
        .unwrap_or_else(|| PathBuf::from("/opt/wasi-sdk/share/wasi-sysroot"));

    // wasi-libc without threads, which matches wasm32-unknown-unknown's single-threaded world.
    let include = sysroot.join("include/wasm32-wasip1");
    let lib = sysroot.join("lib/wasm32-wasip1");
    assert!(
        include.join("stdio.h").exists() && lib.join("libc.a").exists(),
        "building imgui-sys for wasm32-unknown-unknown needs the WASI SDK's sysroot, \
         and it wasn't found at {}. set `WASI_SYSROOT` (or `WASI_SDK_PATH`) to point at it.",
        sysroot.display()
    );

    // wasi-libc's headers only compile when targeting WASI, so compile imgui *as* wasm32-wasip1.
    // its objects are the same wasm32 object format with the same C ABI, so they link into the
    // wasm32-unknown-unknown module fine. as long as nothing calls into WASI (checked by
    // looking for `wasi_snapshot_preview1` imports in the final module), it never knows.
    build.target("wasm32-wasip1");
    build.flag(format!("--sysroot={}", sysroot.display()));
    if let Some(archiver) = wasm_archiver() {
        build.archiver(archiver);
    }
    // cc would otherwise ask rustc to link libc++, which imgui doesn't use.
    build.cpp_link_stdlib(None);

    // file I/O would import WASI's fd_* functions. this also turns off the .ini file, but
    // settings can still be saved and loaded through memory.
    build.define("IMGUI_DISABLE_FILE_FUNCTIONS", None);
    // the debug log echoes to the TTY with `printf`, which drags in stdio and its fd_* imports.
    // the log itself still works and shows in imgui's debug log window.
    build.define("IMGUI_DEBUG_PRINTF(_FMT,...)", Some("((void)0)"));
    // "open in shell" is fork + exec, which neither WASI nor a browser has.
    build.define("IMGUI_DISABLE_DEFAULT_SHELL_FUNCTIONS", None);
    // the default `assert` prints to stderr, which also imports WASI. trap instead, which
    // surfaces in the browser the same way a Rust panic does.
    build.define(
        "IM_ASSERT(_EXPR)",
        Some("((_EXPR) ? (void)0 : __builtin_trap())"),
    );
    // don't link wasi-libc's malloc next to Rust's allocator: the `imgui` crate hands imgui
    // the Rust global allocator through `igSetAllocatorFunctions` before creating anything.
    build.define("IMGUI_DISABLE_DEFAULT_ALLOCATORS", None);

    // see the file for why these exist. if a newer wasi-libc or imgui adds another
    // `wasi_snapshot_preview1` import to the final module, it gets a stub there too.
    build.file("wasm32_unknown_unknown_wasi_stubs.cpp");

    println!("cargo:rustc-link-search=native={}", lib.display());
    // `-bundle` so the whole libc isn't copied into the rlib; it's handed to the final link,
    // which only pulls in the members imgui actually uses.
    println!("cargo:rustc-link-lib=static:-bundle=c");
}

/// The archiver for the wasm objects. cc-rs looks for `llvm-ar` beside the C compiler, and
/// Apple's clang has none, so on macOS it falls back to the system `ar`. That only understands
/// Mach-O and quietly leaves the wasm objects out of `libcimgui.a`. rustup's `llvm-tools`
/// component has an `llvm-ar` on every host, so we use that. An archiver set in the environment
/// still wins, as it does in cc-rs, and without `llvm-tools` the choice is left to cc-rs.
fn wasm_archiver() -> Option<std::path::PathBuf> {
    for var in ["AR_wasm32-wasip1", "AR_wasm32_wasip1", "TARGET_AR", "AR"] {
        println!("cargo:rerun-if-env-changed={}", var);
        if std::env::var_os(var).is_some() {
            return None;
        }
    }

    let host = std::env::var("HOST").ok()?;
    let sysroot = std::process::Command::new(std::env::var_os("RUSTC")?)
        .args(["--print", "sysroot"])
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let sysroot = String::from_utf8(sysroot.stdout).ok()?;

    let llvm_ar = std::path::Path::new(sysroot.trim())
        .join("lib/rustlib")
        .join(&host)
        .join("bin")
        .join(format!("llvm-ar{}", std::env::consts::EXE_SUFFIX));
    if llvm_ar.exists() {
        Some(llvm_ar)
    } else {
        if host.contains("-apple-") {
            println!(
                "cargo:warning=no `llvm-ar` at {}, so the system `ar` will drop the wasm objects \
                 and linking will fail. run `rustup component add llvm-tools`.",
                llvm_ar.display()
            );
        }
        None
    }
}

// Output define args for compiler
fn main() -> std::io::Result<()> {
    // Root of imgui-sys
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));

    println!(
        "cargo:THIRD_PARTY={}",
        manifest_dir.join("third-party").display()
    );
    for (key, value) in DEFINES.iter() {
        println!("cargo:DEFINE_{}={}", key, value.unwrap_or(""));
    }

    // Feature flags - no extra dependencies, so these are queried as
    // env-vars to avoid recompilation of build.rs
    let docking_enabled = std::env::var_os("CARGO_FEATURE_DOCKING").is_some();
    let freetype_enabled = std::env::var_os("CARGO_FEATURE_FREETYPE").is_some();
    let wasm_enabled = std::env::var_os("CARGO_FEATURE_WASM").is_some();

    let cimgui_dir = manifest_dir.join(match (docking_enabled, freetype_enabled) {
        (false, false) => "third-party/imgui-master",
        (true, false) => "third-party/imgui-docking",
        (false, true) => "third-party/imgui-master-freetype",
        (true, true) => "third-party/imgui-docking-freetype",
    });

    // For projects like implot-rs we expose the path to our cimgui
    // files, via `DEP_IMGUI_THIRD_PARTY` env-var, so they can build
    // against the same thing
    println!("cargo:THIRD_PARTY={}", cimgui_dir.display());

    // If we aren't building WASM output, bunch of extra stuff to do
    if !wasm_enabled {
        // C++ compiler
        let mut build = cc::Build::new();
        build.cpp(true);

        // imgui uses C++11 stuff from v1.87 onwards
        build.flag_if_supported("-std=c++11");

        // Set defines for compiler
        for (key, value) in DEFINES.iter() {
            build.define(key, *value);
        }

        let is_wasm_unknown = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap() == "wasm32"
            && std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "unknown";
        if is_wasm_unknown {
            configure_wasm32_unknown_unknown(&mut build);
        }

        // Freetype font rasterizer feature
        #[cfg(feature = "freetype")]
        {
            // Supress warnings:
            // warning: ‘ImFontBuildSrcGlyphFT’ has a field ‘ImFontBuildSrcGlyphFT::Info’ whose type uses the anonymous namespace
            // warning: ‘ImFontBuildSrcDataFT’ has a field ‘ImFontBuildSrcDataFT::Font’ whose type uses the anonymous namespace
            build.flag_if_supported("-Wno-subobject-linkage");

            // Include freetype headers
            for include in find_freetype() {
                build.include(include);
            }

            // Set flag for dear imgui
            build.define("CIMGUI_FREETYPE", None); // Sets IMGUI_ENABLE_FREETYPE
            println!("cargo:DEFINE_IMGUI_ENABLE_FREETYPE=");

            // imgui_freetype.cpp needs access to `#include "imgui.h"`.
            // So we include something like '[...]/third-party/imgui-master/imgui/'
            build.include(dbg!(cimgui_dir.join("imgui")));
        }

        // Which "all imgui" file to use
        let imgui_cpp = match (docking_enabled, freetype_enabled) {
            (false, false) => "include_imgui_master.cpp",
            (true, false) => "include_imgui_docking.cpp",
            (false, true) => "include_imgui_master_freetype.cpp",
            (true, true) => "include_imgui_docking_freetype.cpp",
        };

        // Set up compiler
        let compiler = build.get_compiler();

        // Avoid the if-supported flag functions for easy cases, as they're
        // kinda costly.
        if compiler.is_like_gnu() || compiler.is_like_clang() {
            build.flag("-fno-exceptions").flag("-fno-rtti");
        }

        // Build imgui lib, suppressing warnings.
        build.warnings(false).file(imgui_cpp).compile("libcimgui.a");
    }
    Ok(())
}
