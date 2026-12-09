use std::{env, path::PathBuf, process::Command};

fn run(cmd: &mut Command) {
    let status = cmd.status().expect("could not execute native build tool");
    assert!(status.success(), "native build failed: {cmd:?}");
}

fn main() {
    let target = env::var("TARGET").unwrap();
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    assert!(
        target == "aarch64-linux-android" || target_os == "linux",
        "supported targets are aarch64-linux-android and native Linux"
    );
    println!("cargo:rerun-if-changed=native");
    println!("cargo:rerun-if-changed=vendor/boringssl.lock.json");
    for key in [
        "ALTDB_BORINGSSL_DIR",
        "ALTDB_NATIVE_JOBS",
        "CARGO_NDK_SYSROOT_PATH",
        "CARGO_NDK_SYSROOT_LIBS_PATH",
        "ALTDB_HARMONY_SYSROOT",
        "ALTDB_HARMONY_LLVM",
    ] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    if target_os == "android" && env::var_os("CARGO_NDK_SYSROOT_PATH").is_none() {
        // cargo check / IDE sync only need Rust metadata; our FFI declarations
        // are handwritten and do not require generated bindings. Keep a link
        // requirement so cargo build cannot silently produce an incomplete ELF.
        println!("cargo:rustc-link-lib=static=altdb_crypto");
        println!(
            "cargo:warning=Android metadata only; use cargo ndk -t arm64-v8a -P 30 build for native linking"
        );
        return;
    }
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let source = env::var_os("ALTDB_BORINGSSL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("vendor/boringssl"));
    assert!(
        source.join("CMakeLists.txt").is_file(),
        "BoringSSL is missing; run python3 scripts/fetch-deps.py"
    );
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("native-cargo-ndk");
    let harmony_sysroot = env::var_os("ALTDB_HARMONY_SYSROOT").map(PathBuf::from);
    let mut configure = Command::new("cmake");
    configure
        .arg("-S")
        .arg(root.join("native"))
        .arg("-B")
        .arg(&out)
        .args([
            "-G",
            "Ninja",
            "-DCMAKE_BUILD_TYPE=Release",
            "-DCMAKE_POSITION_INDEPENDENT_CODE=ON",
        ])
        .arg(format!(
            "-DBORINGSSL_SOURCE_DIR={}",
            source.display().to_string().replace('\\', "/")
        ));
    if target_os == "android" {
        let sysroot = PathBuf::from(
            env::var_os("CARGO_NDK_SYSROOT_PATH")
                .expect("build Android with cargo ndk -t arm64-v8a -P 30 build --locked --release"),
        );
        let libs = PathBuf::from(env::var_os("CARGO_NDK_SYSROOT_LIBS_PATH").unwrap());
        // cargo-ndk 4.1.2 exports <ndk>/toolchains/llvm/prebuilt/<host>/sysroot,
        // but not the NDK root. Let CMake select its tools from that same NDK;
        // never select a host tag or search SDK installations ourselves.
        let ndk = sysroot
            .ancestors()
            .nth(5)
            .expect("invalid cargo-ndk sysroot");
        configure
            .arg(format!(
                "-DCMAKE_ANDROID_NDK={}",
                ndk.display().to_string().replace('\\', "/")
            ))
            .args([
                "-DCMAKE_SYSTEM_NAME=Android",
                "-DCMAKE_SYSTEM_VERSION=30",
                "-DCMAKE_ANDROID_ARCH_ABI=arm64-v8a",
                "-DCMAKE_ANDROID_STL_TYPE=c++_static",
            ]);
        println!("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384");
        // The API-specific directory must precede the common directory, which
        // contains libc.a alongside libc++_static.a. Otherwise -lc accidentally
        // picks static bionic while using the dynamic Android startup objects.
        println!(
            "cargo:rustc-link-search=native={}",
            libs.join("30").display()
        );
        println!("cargo:rustc-link-search=native={}", libs.display());
    } else if let Some(sysroot) = harmony_sysroot.as_ref() {
        let llvm = env::var_os("ALTDB_HARMONY_LLVM")
            .map(PathBuf::from)
            .expect("ALTDB_HARMONY_LLVM is required with ALTDB_HARMONY_SYSROOT");
        let target_lib = sysroot.join("usr/lib/aarch64-linux-ohos");
        configure
            .args([
                "-DCMAKE_SYSTEM_NAME=Linux",
                "-DCMAKE_SYSTEM_PROCESSOR=aarch64",
                "-DCMAKE_TRY_COMPILE_TARGET_TYPE=STATIC_LIBRARY",
                "-DOPENSSL_NO_ASM=1",
            ])
            .arg(format!(
                "-DCMAKE_C_COMPILER={}",
                llvm.join("bin/clang").display()
            ))
            .arg(format!(
                "-DCMAKE_CXX_COMPILER={}",
                llvm.join("bin/clang++").display()
            ))
            .arg(format!(
                "-DCMAKE_C_FLAGS=--target=aarch64-linux-ohos --sysroot={}",
                sysroot.display()
            ))
            .arg(format!(
                "-DCMAKE_CXX_FLAGS=--target=aarch64-linux-ohos --sysroot={} -I{}/include/c++",
                sysroot.display(),
                llvm.display()
            ))
            .arg(format!(
                "-DCMAKE_EXE_LINKER_FLAGS=--target=aarch64-linux-ohos --sysroot={} -L{} -L{}/c++",
                sysroot.display(),
                target_lib.display(),
                llvm.join("lib/aarch64-linux-ohos").display()
            ));
        println!("cargo:rustc-link-search=native={}", target_lib.display());
        println!(
            "cargo:rustc-link-search=native={}",
            llvm.join("lib/aarch64-linux-ohos").display()
        );
        println!(
            "cargo:rustc-link-search=native={}",
            llvm.join("lib/aarch64-linux-ohos/c++").display()
        );
        println!(
            "cargo:rustc-link-arg={}",
            llvm.join("lib/clang/15.0.4/lib/aarch64-linux-ohos/libclang_rt.builtins.a")
                .display()
        );
    }
    run(&mut configure);
    run(Command::new("cmake")
        .arg("--build")
        .arg(&out)
        .args(["--target", "altdb_crypto", "--parallel"])
        .arg(env::var("ALTDB_NATIVE_JOBS").unwrap_or_else(|_| "4".into())));
    println!(
        "cargo:rustc-link-search=native={}",
        out.join("lib").display()
    );
    for lib in ["altdb_crypto", "ssl", "crypto"] {
        println!("cargo:rustc-link-lib=static={lib}");
    }
    if target_os == "android" || harmony_sysroot.is_some() {
        println!("cargo:rustc-link-lib=static=c++_static");
        println!("cargo:rustc-link-lib=static=c++abi");
        if harmony_sysroot.is_some() {
            println!("cargo:rustc-link-lib=static=unwind");
        }
    } else {
        println!("cargo:rustc-link-lib=stdc++");
    }
}
