//! ffmpeg 내장: 환경변수 SENSE_CULL_FFMPEG_DIR 에 ffmpeg/ffprobe 실행 파일이 있으면
//! 압축해서 exe 안에 넣는다. 없으면 내장 없이 빌드(개발용, 외부 ffmpeg 사용).

use std::io::Write;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=SENSE_CULL_FFMPEG_DIR");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let ext = if windows { ".exe" } else { "" };

    let mut code = String::new();
    let dir = std::env::var("SENSE_CULL_FFMPEG_DIR").ok().map(PathBuf::from);
    for name in ["ffmpeg", "ffprobe"] {
        let konst = name.to_uppercase();
        let src = dir.as_ref().map(|d| d.join(format!("{name}{ext}"))).filter(|p| p.is_file());
        match src {
            Some(src) => {
                println!("cargo:rerun-if-changed={}", src.display());
                let raw = std::fs::read(&src).unwrap();
                let packed = miniz_oxide::deflate::compress_to_vec(&raw, 9);
                let dst = out.join(format!("{name}.deflate"));
                std::fs::File::create(&dst).unwrap().write_all(&packed).unwrap();
                code += &format!("pub const {konst}: Option<(&[u8], usize)> = Some((include_bytes!({:?}), {}));\n", dst.display().to_string(), raw.len());
            }
            None => code += &format!("pub const {konst}: Option<(&[u8], usize)> = None;\n"),
        }
    }
    std::fs::write(out.join("embedded_ffmpeg.rs"), code).unwrap();
}
