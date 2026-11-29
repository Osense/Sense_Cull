// 릴리스 빌드에서 콘솔 창 숨기기
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod app;
mod apply;
mod audio;
mod config;
mod fonts;
mod grade;
mod loader;
mod model;
mod photo;
mod scan;
mod export;
mod import;
mod keymap;
mod meta;
mod scrub;
mod theme;
#[cfg(sc_libav)]
mod libav;
mod video;
mod xmlexport;
mod xmp;

fn main() -> eframe::Result {
    // 속도 측정: sense_cull --bench 영상파일
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 3 && args[1] == "--speed" {
        speed(std::path::Path::new(&args[2]));
        return Ok(());
    }
    // 촬영 정보 확인: sense_cull --meta 파일...
    if args.len() >= 3 && args[1] == "--meta" {
        for a in &args[2..] {
            let p = std::path::Path::new(a);
            if let Some(k) = model::Kind::from_path(p) {
                let t = std::time::Instant::now();
                let m = meta::read(p, k);
                println!("{a} ({:.1} ms)\n  {m:?}", t.elapsed().as_secs_f64() * 1000.0);
            }
        }
        return Ok(());
    }
    if args.len() == 3 && args[1] == "--bench" {
        bench(std::path::Path::new(&args[2]));
        return Ok(());
    }
    let opts = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_title("쎈스컬 Sense Cull").with_inner_size([1440.0, 900.0]).with_min_inner_size([900.0, 600.0]).with_icon(std::sync::Arc::new(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).unwrap_or_default())),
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
            if let Err(e) = video::grab(p, t, if kf { video::KEY } else { 0 }, w, h) {
                eprintln!("{name} 실패: {e}");
            }
        }
        println!("{name}: 평균 {:.0} ms", s.elapsed().as_secs_f64() * 1000.0 / pts.len() as f64);
    }
    // 한 프레임씩 앞으로(재생/'.' 키)
    let n = 60;
    let t0 = info.duration * 0.3;
    let mut prev = video::grab(p, t0, 0, w, h).map(|r| r.1).unwrap_or(t0);
    let mut exact_steps = 0;
    let s = Instant::now();
    for i in 1..=n {
        if let Ok((_, got)) = video::grab(p, t0 + i as f64 * info.frame_dur(), 0, w, h) {
            // 정말 한 프레임씩 나아갔는지 확인
            if ((got - prev) / info.frame_dur() - 1.0).abs() < 0.25 {
                exact_steps += 1;
            }
            prev = got;
        }
    }
    let per = s.elapsed().as_secs_f64() / n as f64;
    println!("이어서 한 프레임씩: 평균 {:.0} ms ({:.1} fps), 정확히 1프레임씩 이동 {exact_steps}/{n}", per * 1000.0, 1.0 / per);
    bench_audio(p, &info, w, h);
}

/// 소리: 재생용 디코딩 비용, 소리와 같이 돌릴 때 영상 속도, 파형 생성 시간
#[cfg(sc_libav)]
fn bench_audio(p: &std::path::Path, info: &video::VideoInfo, w: u32, h: u32) {
    use std::time::Instant;
    if !info.has_audio {
        return println!("오디오: 없음");
    }
    let mut a = match libav::AudioDecoder::open(p, 48000, 2) {
        Ok(a) => a,
        Err(e) => return eprintln!("오디오 열기 실패: {e}"),
    };
    // 10초 분량 소리 디코딩 시간
    a.seek(info.duration * 0.3);
    let mut buf = vec![0f32; 2048 * 2];
    let (mut got, s) = (0usize, Instant::now());
    while got < 480_000 {
        let n = a.read(&mut buf);
        if n == 0 {
            break;
        }
        got += n;
    }
    let el = s.elapsed().as_secs_f64();
    println!("소리 디코딩: {:.1}초 분량에 {:.1} ms (CPU 한 코어의 {:.2}%)", got as f64 / 48000.0, el * 1000.0, el / (got as f64 / 48000.0) * 100.0);
    // 소리를 실시간 속도로 같이 디코딩하면서 영상 한 프레임씩
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let st = stop.clone();
    let pp = p.to_path_buf();
    let th = std::thread::spawn(move || {
        let mut a = libav::AudioDecoder::open(&pp, 48000, 2).unwrap();
        let mut buf = vec![0f32; 1024 * 2];
        while !st.load(std::sync::atomic::Ordering::Relaxed) {
            if a.read(&mut buf) == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs_f64(1024.0 / 48000.0));
        }
    });
    let n = 60;
    let t0 = info.duration * 0.5;
    let _ = video::grab(p, t0, 0, w, h);
    let s = Instant::now();
    for i in 1..=n {
        let _ = video::grab(p, t0 + i as f64 * info.frame_dur(), 0, w, h);
    }
    let per = s.elapsed().as_secs_f64() / n as f64;
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = th.join();
    println!("소리 켜고 한 프레임씩: 평균 {:.0} ms ({:.1} fps)", per * 1000.0, 1.0 / per);
    let s = Instant::now();
    match audio::waveform(p) {
        Ok(pk) => {
            let loud = pk.iter().map(|&(a, b)| b - a).fold(0f32, f32::max);
            println!("파형 생성: {:.0} ms ({:.0}초 영상, 최대 폭 {loud:.2})", s.elapsed().as_secs_f64() * 1000.0, info.duration)
        }
        Err(e) => println!("파형 실패: {e}"),
    }
}

#[cfg(not(sc_libav))]
fn bench_audio(_: &std::path::Path, _: &video::VideoInfo, _: u32, _: u32) {}

/// 빠르게 보기 실험: 출력 크기·디블로킹 생략·B 프레임 건너뛰기별 속도
fn speed(p: &std::path::Path) {
    use std::time::Instant;
    let info = video::probe(p).expect("열기 실패");
    println!("{} {}x{} {} {:.2}fps {:.1}s", info.codec, info.width, info.height, info.pix_fmt, info.fps, info.duration);
    let pts: Vec<f64> = (0..12).map(|i| info.duration * ((i * 7 % 12) as f64 + 0.5) / 12.5).collect();
    for mw in [1920u32, 1280, 960] {
        let (w, h) = video::out_size(&info, mw);
        for (name, fl) in [("키프레임", video::KEY), ("키프레임+디블로킹생략", video::KEY | video::FAST), ("정확", 0), ("정확+디블로킹생략", video::FAST)] {
            let _ = video::grab(p, pts[0], fl, w, h);
            let s = Instant::now();
            for &t in &pts {
                let _ = video::grab(p, t, fl, w, h);
            }
            println!("{w}px {name}: {:.0} ms", s.elapsed().as_secs_f64() * 1000.0 / pts.len() as f64);
        }
    }
    let (w, h) = video::out_size(&info, 1920);
    for (name, fl) in [("모든 프레임", 0), ("디블로킹 생략", video::FAST), ("B 건너뜀", video::NONREF), ("B 건너뜀+디블로킹 생략", video::FAST | video::NONREF)] {
        let t0 = info.duration * 0.1;
        let _ = video::grab(p, t0, fl, w, h);
        let mut t = t0;
        let mut last = t0;
        let mut shown = 0;
        let s = Instant::now();
        while s.elapsed().as_secs_f64() < 3.0 && t < info.duration - 0.5 {
            t = last + info.frame_dur();
            match video::grab(p, t, fl, w, h) {
                Ok((_, got)) => {
                    last = got.max(t);
                    shown += 1;
                }
                Err(_) => break,
            }
        }
        let el = s.elapsed().as_secs_f64();
        println!("연속 재생 {name}: 화면 {:.0} fps, 영상 시간으로 {:.2}배속까지", shown as f64 / el, (last - t0) / el);
    }
    // 키프레임 미리 읽기: 다 채우는 시간과 꺼내 보는 시간
    #[cfg(sc_libav)]
    {
        let ctx = eframe::egui::Context::default();
        let s = Instant::now();
        let sc = scrub::Scrub::start(p, &info, ctx).unwrap();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(20));
            let (n, total) = sc.progress();
            if total > 0 && n >= total {
                println!("키프레임 미리 읽기: {n}개, {:.2}초 ({:.1}초 분량 영상)", s.elapsed().as_secs_f64(), info.duration);
                break;
            }
            if s.elapsed().as_secs() > 120 {
                println!("미리 읽기 시간 초과 {n}/{total}");
                break;
            }
        }
        let s = Instant::now();
        let mut k = 0;
        for &t in &pts {
            if let Some((_, jpg)) = sc.get(t) {
                if scrub::decode(&jpg).is_some() {
                    k += 1;
                }
            }
        }
        println!("미리 읽은 키프레임 꺼내 보기: 평균 {:.1} ms ({k}/{})", s.elapsed().as_secs_f64() * 1000.0 / pts.len() as f64, pts.len());
    }
}
