//! 설정과 "아직 적용 안 한 표시"를 앱 데이터 폴더에 저장한다(원본 폴더에는 아무것도 안 씀).

use crate::model::Marks;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    pub favorites: Vec<Option<PathBuf>>,
    pub last_folder: Option<PathBuf>,
    pub recursive: bool,
    pub rename_rule: String,
    pub use_rule: bool,
    pub verify_copy: bool,
    pub write_xmp: bool,
    pub auto_advance: bool,
    /// 모니터링 LUT·보정(화면에만 적용)
    pub tech_lut: Option<String>,
    pub look_lut: Option<String>,
    pub tech_on: bool,
    pub look_on: bool,
    pub adjust_on: bool,
    pub adjust: crate::grade::Adjust,
    /// LUT 적용 강도 0..1
    pub tech_mix: f32,
    pub look_mix: f32,
    /// 적용할 때 프리미어·다빈치용 XML 도 만들기
    pub xml_on_apply: bool,
    /// 화면 언어 "ko" / "en". 비어 있으면 운영체제 언어를 따른다.
    pub lang: String,
    /// 처음 실행 안내를 봤는지
    pub seen_welcome: bool,
    /// XML: 구간 없는 채택 클립은 통째로
    pub xml_whole: bool,
    /// 최근 쓴 키워드(빠르게 다시 넣기)
    pub recent_keywords: Vec<String>,
    /// 장면 나누기: 촬영 간격이 이 분 이상이면 새 장면
    pub scene_gap_min: u32,
    /// 카드 가져오기 설정
    pub import_dest: Option<PathBuf>,
    pub import_backup: Option<PathBuf>,
    pub import_rule: String,
    /// 화면 모드: dark / light / system
    pub theme: String,
    /// 내보내기 창 설정
    pub export: crate::export::Opts,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            favorites: vec![None; 9],
            last_folder: None,
            recursive: false,
            rename_rule: "{촬영일}_{폴더명}_{번호}".into(),
            use_rule: false,
            verify_copy: true,
            write_xmp: true,
            auto_advance: false,
            tech_lut: None,
            look_lut: None,
            tech_on: true,
            look_on: true,
            adjust_on: true,
            adjust: Default::default(),
            tech_mix: 1.0,
            look_mix: 1.0,
            xml_on_apply: false,
            lang: String::new(),
            seen_welcome: false,
            xml_whole: true,
            recent_keywords: vec!["인터뷰".into(), "B롤".into(), "드론".into(), "풍경".into(), "인물".into()],
            scene_gap_min: 10,
            import_dest: None,
            import_backup: None,
            import_rule: "{년}-{월}-{일}".into(),
            export: Default::default(),
            theme: "dark".into(),
        }
    }
}

pub struct Store {
    dirs: Option<directories::ProjectDirs>,
}

impl Store {
    pub fn new() -> Self {
        Self { dirs: directories::ProjectDirs::from("", "Osense", "SenseCull") }
    }
    fn file(&self, name: &str) -> Option<PathBuf> {
        let d = self.dirs.as_ref()?.config_dir().to_path_buf();
        std::fs::create_dir_all(&d).ok()?;
        Some(d.join(name))
    }
    /// 불러온 LUT(.cube)를 보관하는 폴더
    pub fn lut_dir(&self) -> Option<PathBuf> {
        let d = self.dirs.as_ref()?.config_dir().join("luts");
        std::fs::create_dir_all(&d).ok()?;
        Some(d)
    }
    pub fn cache_dir(&self) -> Option<PathBuf> {
        let d = self.dirs.as_ref()?.cache_dir().join("thumbs");
        std::fs::create_dir_all(&d).ok()?;
        Some(d)
    }
    pub fn load_config(&self) -> Config {
        let mut c: Config = self
            .file("config.json")
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        c.favorites.resize(9, None);
        c
    }
    pub fn save_config(&self, c: &Config) {
        if let Some(f) = self.file("config.json") {
            let _ = std::fs::write(f, serde_json::to_vec_pretty(c).unwrap_or_default());
        }
    }
    /// 경로 → 표시. 적용 전에 앱을 꺼도 표시가 남는다.
    pub fn load_pending(&self) -> HashMap<String, Marks> {
        self.file("pending.json")
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    pub fn save_pending(&self, p: &HashMap<String, Marks>) {
        if let Some(f) = self.file("pending.json") {
            let tmp = f.with_extension("tmp");
            if std::fs::write(&tmp, serde_json::to_vec(p).unwrap_or_default()).is_ok() {
                let _ = std::fs::rename(tmp, f);
            }
        }
    }
}
