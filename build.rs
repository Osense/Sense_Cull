//! ffmpeg 라이브러리 정적 링크.
//! 환경변수 SENSE_CULL_FFMPEG_DIR 가 scripts/build-ffmpeg.sh 결과 폴더(include/, lib/)를 가리키면
//! native/scdec.c 를 컴파일해 libav* 와 함께 exe 안에 넣고 `sc_libav` cfg 를 켠다.
//! 없으면(개발용) 외부 ffmpeg/ffprobe 실행 방식으로 빌드된다.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=SENSE_CULL_FFMPEG_DIR");
    println!("cargo:rerun-if-changed=native/scdec.c");
    println!("cargo:rustc-check-cfg=cfg(sc_libav)");
    println!("cargo:rerun-if-changed=assets/sense-cull.ico");

    // 윈도우 exe 아이콘
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/sense-cull.rc", embed_resource::NONE).manifest_optional().unwrap();
    }

    let Some(dir) = std::env::var_os("SENSE_CULL_FFMPEG_DIR").map(PathBuf::from) else { return };
    let pc_dir = dir.join("lib").join("pkgconfig");
    assert!(pc_dir.is_dir(), "SENSE_CULL_FFMPEG_DIR 에 lib/pkgconfig 가 없습니다: {}", dir.display());

    cc::Build::new().file("native/scdec.c").include(dir.join("include")).opt_level(2).warnings(false).compile("scdec");

    // 정적 링크에 필요한 라이브러리 목록은 pkg-config 가 알려 준다(플랫폼마다 다름)
    let out = Command::new("pkg-config")
        .env("PKG_CONFIG_LIBDIR", &pc_dir)
        .env("PKG_CONFIG_PATH", &pc_dir)
        .env("PKG_CONFIG_ALLOW_SYSTEM_LIBS", "1")
        .args(["--static", "--libs", "libavformat", "libavcodec", "libswscale", "libswresample", "libavutil"])
        .output()
        .expect("pkg-config 실행 실패");
    assert!(out.status.success(), "pkg-config 실패: {}", String::from_utf8_lossy(&out.stderr));
    let flags = String::from_utf8(out.stdout).unwrap();
    println!("cargo:rustc-link-search=native={}", dir.join("lib").display());
    let ours = ["avformat", "avcodec", "swscale", "swresample", "avutil", "dav1d"];
    let mut it = flags.split_whitespace();
    while let Some(f) = it.next() {
        if let Some(p) = f.strip_prefix("-L") {
            println!("cargo:rustc-link-search=native={p}");
        } else if let Some(l) = f.strip_prefix("-l") {
            if ours.contains(&l) {
                println!("cargo:rustc-link-lib=static={l}");
            } else if l != "pthread" || !std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|o| o == "windows") {
                println!("cargo:rustc-link-lib={l}");
            }
        } else if f == "-framework" {
            if let Some(fw) = it.next() {
                println!("cargo:rustc-link-lib=framework={fw}");
            }
        }
    }
    println!("cargo:rustc-cfg=sc_libav");
}
