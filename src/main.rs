// 릴리스 빌드에서 콘솔 창 숨기기
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod apply;
mod config;
mod fonts;
mod loader;
mod model;
mod photo;
mod scan;
#[cfg(sc_libav)]
mod libav;
mod video;
mod xmp;

fn main() -> eframe::Result {
    // 속도 측정: sense_cull --bench 영상파일
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 3 && args[1] == "--bench" {
        bench(std::path::Path::new(&args[2]));
        return Ok(());
    }
    let opts = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_title("쎈스컬 Sense Cull").with_inner_size([1440.0, 900.0]).with_min_inner_size([900.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native("Sense Cull", opts, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}

/// 디코딩 속도 측정(콘솔 출력). 화면 폭 1920 기준.
fn bench(p: &std::path::Path) {
    use std::time::Instant;
    let info = match video::probe(p) {
        Ok(i) => i,
        Err(e) => return eprintln!("열기 실패: {e}"),
    };
    let (w, h) = video::out_size(&info, 1920);
    println!("{} {}x{} {} {:.2}fps {:.1}s  (ffmpeg 내장: {})", info.codec, info.width, info.height, info.pix_fmt, info.fps, info.duration, video::BUILTIN);
    let pts: Vec<f64> = (0..10).map(|i| info.duration * ((i * 7 % 10) as f64 + 0.5) / 10.5).collect();
    for (name, kf) in [("키프레임 탐색", true), ("정확한 프레임 탐색", false)] {
        let s = Instant::now();
        for &t in &pts {
            if let Err(e) = video::grab(p, t, kf, w, h) {
                eprintln!("{name} 실패: {e}");
            }
        }
        println!("{name}: 평균 {:.0} ms", s.elapsed().as_secs_f64() * 1000.0 / pts.len() as f64);
    }
    // 한 프레임씩 앞으로(재생/'.' 키)
    let n = 60;
    let t0 = info.duration * 0.3;
    let mut prev = video::grab(p, t0, false, w, h).map(|r| r.1).unwrap_or(t0);
    let mut exact_steps = 0;
    let s = Instant::now();
    for i in 1..=n {
        if let Ok((_, got)) = video::grab(p, t0 + i as f64 * info.frame_dur(), false, w, h) {
            // 정말 한 프레임씩 나아갔는지 확인
            if ((got - prev) / info.frame_dur() - 1.0).abs() < 0.25 {
                exact_steps += 1;
            }
            prev = got;
        }
    }
    let per = s.elapsed().as_secs_f64() / n as f64;
    println!("이어서 한 프레임씩: 평균 {:.0} ms ({:.1} fps), 정확히 1프레임씩 이동 {exact_steps}/{n}", per * 1000.0, 1.0 / per);
}
