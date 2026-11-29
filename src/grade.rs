//! 모니터링용 색 보정: 테크니컬 LUT → 간단 보정(노출·대비·채도·색온도) → 룩 LUT.
//!
//! **화면에만** 적용하고 원본 파일에는 아무것도 쓰지 않는다.
//! 세 단계를 하나의 3D LUT 로 미리 합쳐(굽기) 두고, 그래픽카드가 화면에 그릴 때
//! 픽셀마다 그 LUT 를 한 번 찾아본다(하드웨어 3선형 보간). 그래서 디코딩 속도에는 영향이 없다.

use eframe::egui;
use eframe::egui_glow;
use eframe::glow::{self, HasContext};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

// ───────────────────────── .cube 읽기 ─────────────────────────

#[derive(Clone, Debug)]
pub struct Lut {
    /// 3D 면 n×n×n, 1D 면 n
    n: usize,
    is_3d: bool,
    /// 3D: r 이 가장 빨리 바뀌는 순서(.cube 표준)
    data: Vec<[f32; 3]>,
    min: [f32; 3],
    max: [f32; 3],
}

impl Lut {
    pub fn parse(text: &str) -> Result<Lut, String> {
        let (mut n3, mut n1) = (0usize, 0usize);
        let (mut min, mut max) = ([0f32; 3], [1f32; 3]);
        let mut data = Vec::new();
        for line in text.lines() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            let mut it = l.split_whitespace();
            let key = it.next().unwrap_or("");
            let nums = |it: std::str::SplitWhitespace| -> Vec<f32> { it.filter_map(|v| v.parse().ok()).collect() };
            match key {
                "TITLE" => {}
                "LUT_3D_SIZE" => n3 = it.next().and_then(|v| v.parse().ok()).ok_or(crate::i18n::tr("LUT_3D_SIZE 값 오류", "Bad LUT_3D_SIZE"))?,
                "LUT_1D_SIZE" => n1 = it.next().and_then(|v| v.parse().ok()).ok_or(crate::i18n::tr("LUT_1D_SIZE 값 오류", "Bad LUT_1D_SIZE"))?,
                "DOMAIN_MIN" => {
                    let v = nums(it);
                    if v.len() == 3 {
                        min = [v[0], v[1], v[2]];
                    }
                }
                "DOMAIN_MAX" => {
                    let v = nums(it);
                    if v.len() == 3 {
                        max = [v[0], v[1], v[2]];
                    }
                }
                k if k.parse::<f32>().is_ok() => {
                    let v: Vec<f32> = l.split_whitespace().filter_map(|v| v.parse().ok()).collect();
                    if v.len() != 3 {
                        return Err(t!("숫자 줄 형식 오류: {l}", "Bad data line: {l}"));
                    }
                    data.push([v[0], v[1], v[2]]);
                }
                _ => {} // LUT_IN_VIDEO_RANGE 등 모르는 키는 무시
            }
        }
        let (n, is_3d, need) = match (n3, n1) {
            (n, _) if n >= 2 => (n, true, n * n * n),
            (_, n) if n >= 2 => (n, false, n),
            _ => return Err(crate::i18n::tr("LUT_3D_SIZE / LUT_1D_SIZE 가 없습니다", "LUT_3D_SIZE / LUT_1D_SIZE missing").into()),
        };
        if n > 256 || data.len() < need {
            return Err(t!("데이터 개수가 맞지 않습니다({} / {need})", "Wrong number of entries ({} / {need})", data.len()));
        }
        data.truncate(need);
        Ok(Lut { n, is_3d, data, min, max })
    }

    pub fn size(&self) -> usize {
        self.n
    }

    /// 0..1 입력 → 출력(3선형 보간)
    pub fn sample(&self, c: [f32; 3]) -> [f32; 3] {
        let n = self.n;
        let f = |i: usize| ((c[i] - self.min[i]) / (self.max[i] - self.min[i]).max(1e-6)).clamp(0.0, 1.0) * (n - 1) as f32;
        let p = [f(0), f(1), f(2)];
        if !self.is_3d {
            let mut o = [0f32; 3];
            for (ch, &x) in p.iter().enumerate() {
                let i0 = (x as usize).min(n - 2);
                let t = x - i0 as f32;
                o[ch] = self.data[i0][ch] * (1.0 - t) + self.data[i0 + 1][ch] * t;
            }
            return o;
        }
        let i0 = [(p[0] as usize).min(n - 2), (p[1] as usize).min(n - 2), (p[2] as usize).min(n - 2)];
        let t = [p[0] - i0[0] as f32, p[1] - i0[1] as f32, p[2] - i0[2] as f32];
        let at = |r: usize, g: usize, b: usize| self.data[r + n * (g + n * b)];
        let mut o = [0f32; 3];
        for (dr, wr) in [(0, 1.0 - t[0]), (1, t[0])] {
            for (dg, wg) in [(0, 1.0 - t[1]), (1, t[1])] {
                for (db, wb) in [(0, 1.0 - t[2]), (1, t[2])] {
                    let w = wr * wg * wb;
                    if w > 0.0 {
                        let v = at(i0[0] + dr, i0[1] + dg, i0[2] + db);
                        o[0] += v[0] * w;
                        o[1] += v[1] * w;
                        o[2] += v[2] * w;
                    }
                }
            }
        }
        o
    }
}

// ───────────────────────── 간단 보정 ─────────────────────────

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(default)]
pub struct Adjust {
    /// 노출(EV, -3..3)
    pub exposure: f32,
    /// 대비(-1..1)
    pub contrast: f32,
    /// 채도(0..2, 1 = 그대로)
    pub saturation: f32,
    /// 색온도(-1 차갑게 .. 1 따뜻하게)
    pub temperature: f32,
}

impl Default for Adjust {
    fn default() -> Self {
        Self { exposure: 0.0, contrast: 0.0, saturation: 1.0, temperature: 0.0 }
    }
}

impl Adjust {
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }
    /// 화면용(감마) RGB 0..1 에 적용
    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        // 노출·색온도는 선형 빛에서
        let gain = 2f32.powf(self.exposure);
        let wb = [1.0 + 0.12 * self.temperature, 1.0, 1.0 - 0.12 * self.temperature];
        let mut v = [0f32; 3];
        for i in 0..3 {
            let lin = c[i].max(0.0).powf(2.2) * gain * wb[i];
            v[i] = lin.max(0.0).powf(1.0 / 2.2);
        }
        // 대비: 중간 회색(18% → 감마 약 0.46)을 기준으로
        let k = 1.0 + self.contrast;
        for x in v.iter_mut() {
            *x = (*x - 0.46) * k + 0.46;
        }
        // 채도
        let y = 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
        for x in v.iter_mut() {
            *x = (y + (*x - y) * self.saturation).clamp(0.0, 1.0);
        }
        v
    }
}

/// 세 단계를 합친 3D LUT. 없으면 None(그대로 표시).
/// `tech`, `look` 은 (LUT, 적용 강도 0..1). 강도는 원래 색과 LUT 결과를 섞는 비율.
pub fn bake(tech: Option<(&Lut, f32)>, adj: Option<&Adjust>, look: Option<(&Lut, f32)>) -> Option<(usize, Vec<f32>)> {
    let adj = adj.filter(|a| !a.is_identity());
    let tech = tech.filter(|(_, k)| *k > 0.001);
    let look = look.filter(|(_, k)| *k > 0.001);
    if tech.is_none() && adj.is_none() && look.is_none() {
        return None;
    }
    // 원본 LUT 크기를 따르되 33~65
    let n = [tech, look].iter().flatten().map(|(l, _)| l).filter(|l| l.is_3d).map(|l| l.size()).max().unwrap_or(33).clamp(33, 65);
    let mut out = Vec::with_capacity(n * n * n * 3);
    let s = 1.0 / (n - 1) as f32;
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                let mut c = [r as f32 * s, g as f32 * s, b as f32 * s];
                if let Some((l, k)) = tech {
                    let o = l.sample(c);
                    c = [c[0] + (o[0] - c[0]) * k, c[1] + (o[1] - c[1]) * k, c[2] + (o[2] - c[2]) * k];
                }
                if let Some(a) = adj {
                    c = a.apply(c);
                }
                if let Some((l, k)) = look {
                    let o = l.sample(c);
                    c = [c[0] + (o[0] - c[0]) * k, c[1] + (o[1] - c[1]) * k, c[2] + (o[2] - c[2]) * k];
                }
                out.extend(c.iter().map(|v| v.clamp(0.0, 1.0)));
            }
        }
    }
    Some((n, out))
}

// ───────────────────────── LUT 보관함 ─────────────────────────

/// 프로그램 안(앱 데이터 폴더)에 복사해 둔 .cube 목록
pub struct Library {
    dir: Option<PathBuf>,
    pub names: Vec<String>,
    cache: std::collections::HashMap<String, Result<Arc<Lut>, String>>,
}

impl Library {
    pub fn new(dir: Option<PathBuf>) -> Self {
        let mut l = Self { dir, names: vec![], cache: Default::default() };
        l.refresh();
        l
    }
    pub fn refresh(&mut self) {
        self.names = self
            .dir
            .as_ref()
            .and_then(|d| std::fs::read_dir(d).ok())
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("cube")))
                    .filter_map(|e| e.path().file_stem().map(|s| s.to_string_lossy().into_owned()))
                    .collect()
            })
            .unwrap_or_default();
        self.names.sort_by_key(|n| n.to_lowercase());
        self.cache.clear();
    }
    /// 바깥 .cube 를 보관함으로 복사(읽어서 검사한 뒤). 반환: 이름
    pub fn import(&mut self, src: &Path) -> Result<String, String> {
        let text = std::fs::read_to_string(src).map_err(|e| format!("{}: {e}", src.display()))?;
        Lut::parse(&text).map_err(|e| format!("{}: {e}", src.display()))?;
        let dir = self.dir.as_ref().ok_or(crate::i18n::tr("저장 폴더 없음", "No storage folder"))?;
        let name = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "lut".into());
        std::fs::write(dir.join(format!("{name}.cube")), text).map_err(|e| e.to_string())?;
        self.refresh();
        Ok(name)
    }
    pub fn remove(&mut self, name: &str) {
        if let Some(d) = &self.dir {
            let _ = std::fs::remove_file(d.join(format!("{name}.cube")));
        }
        self.refresh();
    }
    pub fn get(&mut self, name: &str) -> Result<Arc<Lut>, String> {
        let dir = self.dir.clone();
        self.cache
            .entry(name.to_string())
            .or_insert_with(|| {
                let p = dir.ok_or(crate::i18n::tr("저장 폴더 없음", "No storage folder"))?.join(format!("{name}.cube"));
                let t = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
                Lut::parse(&t).map(Arc::new)
            })
            .clone()
    }
}

// ───────────────────────── 화면에 그리기(GPU) ─────────────────────────

#[derive(Default)]
struct Gl {
    tried: bool,
    program: Option<glow::Program>,
    vao: Option<glow::VertexArray>,
    lut: Option<glow::Texture>,
    lut_n: usize,
    /// 다음에 그릴 때 올릴 LUT
    upload: Option<(usize, Vec<f32>)>,
    failed: Option<String>,
}

/// UI 쪽에서 들고 있는 핸들. 그리기는 egui 의 그리기 콜백에서 한다.
#[derive(Clone, Default)]
pub struct Renderer {
    gl: Arc<Mutex<Gl>>,
}

impl Renderer {
    /// 새 LUT 를 다음 그리기 때 올린다
    pub fn set_lut(&self, baked: (usize, Vec<f32>)) {
        self.gl.lock().unwrap().upload = Some(baked);
    }
    pub fn error(&self) -> Option<String> {
        self.gl.lock().unwrap().failed.clone()
    }
    /// `tex` 를 `rect` 에 LUT 를 거쳐 그린다
    pub fn paint(&self, painter: &egui::Painter, tex: egui::TextureId, rect: egui::Rect) {
        let gl = self.gl.clone();
        let cb = egui_glow::CallbackFn::new(move |_info, p| {
            let mut s = gl.lock().unwrap();
            unsafe { s.draw(p, tex) };
        });
        painter.add(egui::PaintCallback { rect, callback: Arc::new(cb) });
    }
    pub fn destroy(&self, gl: &glow::Context) {
        let mut s = self.gl.lock().unwrap();
        unsafe {
            if let Some(p) = s.program.take() {
                gl.delete_program(p);
            }
            if let Some(v) = s.vao.take() {
                gl.delete_vertex_array(v);
            }
            if let Some(t) = s.lut.take() {
                gl.delete_texture(t);
            }
        }
    }
}

const VS: &str = r#"
const vec2 P[4] = vec2[4](vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0), vec2(1.0, 1.0));
out vec2 v_uv;
void main() {
    vec2 p = P[gl_VertexID];
    v_uv = vec2((p.x + 1.0) * 0.5, 1.0 - (p.y + 1.0) * 0.5);
    gl_Position = vec4(p, 0.0, 1.0);
}
"#;

const FS: &str = r#"
uniform sampler2D u_img;
uniform sampler3D u_lut;
uniform float u_scale;
uniform float u_offset;
in vec2 v_uv;
out vec4 f_color;
void main() {
    vec3 c = texture(u_img, v_uv).rgb;
    c = texture(u_lut, c * u_scale + u_offset).rgb;
    f_color = vec4(c, 1.0);
}
"#;

impl Gl {
    unsafe fn init(&mut self, gl: &glow::Context) -> Result<(), String> {
        let ver = egui_glow::ShaderVersion::get(gl);
        if !ver.is_new_shader_interface() {
            return Err(t!("그래픽 드라이버가 오래되어 LUT 를 쓸 수 없어요({ver:?})", "The graphics driver is too old for LUTs ({ver:?})"));
        }
        let head = format!("{}{}", ver.version_declaration(), if ver.is_embedded() { "precision highp float;\nprecision highp sampler3D;\n" } else { "" });
        unsafe {
            let program = gl.create_program()?;
            let mut shaders = vec![];
            for (kind, src) in [(glow::VERTEX_SHADER, VS), (glow::FRAGMENT_SHADER, FS)] {
                let sh = gl.create_shader(kind)?;
                gl.shader_source(sh, &format!("{head}{src}"));
                gl.compile_shader(sh);
                if !gl.get_shader_compile_status(sh) {
                    return Err(t!("셰이더 오류: {}", "Shader error: {}", gl.get_shader_info_log(sh)));
                }
                gl.attach_shader(program, sh);
                shaders.push(sh);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(t!("셰이더 연결 오류: {}", "Shader link error: {}", gl.get_program_info_log(program)));
            }
            for sh in shaders {
                gl.detach_shader(program, sh);
                gl.delete_shader(sh);
            }
            self.program = Some(program);
            self.vao = Some(gl.create_vertex_array()?);
            let t = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_3D, Some(t));
            for (k, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_R, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_3D, k, v as i32);
            }
            gl.bind_texture(glow::TEXTURE_3D, None);
            self.lut = Some(t);
        }
        Ok(())
    }

    unsafe fn draw(&mut self, p: &egui_glow::Painter, tex: egui::TextureId) {
        let gl = p.gl().clone();
        if !self.tried {
            self.tried = true;
            if let Err(e) = unsafe { self.init(&gl) } {
                self.failed = Some(e);
            }
        }
        let (Some(program), Some(vao), Some(lut), Some(img)) = (self.program, self.vao, self.lut, p.texture(tex)) else {
            return;
        };
        unsafe {
            if let Some((n, data)) = self.upload.take() {
                // 8bit 로 올린다(어느 그래픽카드든 보간 지원). 화면 출력도 8bit 라 충분.
                let bytes: Vec<u8> = data.iter().map(|v| (v * 255.0 + 0.5) as u8).collect();
                gl.bind_texture(glow::TEXTURE_3D, Some(lut));
                gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
                gl.tex_image_3d(glow::TEXTURE_3D, 0, glow::RGB8 as i32, n as i32, n as i32, n as i32, 0, glow::RGB, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(&bytes)));
                self.lut_n = n;
            }
            if self.lut_n == 0 {
                return;
            }
            let n = self.lut_n as f32;
            gl.disable(glow::BLEND);
            gl.use_program(Some(program));
            gl.bind_vertex_array(Some(vao));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(img));
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_3D, Some(lut));
            gl.uniform_1_i32(gl.get_uniform_location(program, "u_img").as_ref(), 0);
            gl.uniform_1_i32(gl.get_uniform_location(program, "u_lut").as_ref(), 1);
            // 격자 칸 가운데를 찍도록
            gl.uniform_1_f32(gl.get_uniform_location(program, "u_scale").as_ref(), (n - 1.0) / n);
            gl.uniform_1_f32(gl.get_uniform_location(program, "u_offset").as_ref(), 0.5 / n);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            gl.bind_texture(glow::TEXTURE_3D, None);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_vertex_array(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity_cube(n: usize) -> String {
        let mut s = format!("TITLE \"id\"\nLUT_3D_SIZE {n}\n");
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    let f = |v: usize| v as f32 / (n - 1) as f32;
                    s += &format!("{} {} {}\n", f(r), f(g), f(b));
                }
            }
        }
        s
    }

    #[test]
    fn identity_lut_keeps_colors() {
        let l = Lut::parse(&identity_cube(17)).unwrap();
        for c in [[0.1, 0.5, 0.9], [0.0, 1.0, 0.33], [0.77, 0.2, 0.6]] {
            let o = l.sample(c);
            for i in 0..3 {
                assert!((o[i] - c[i]).abs() < 1e-4, "{c:?} -> {o:?}");
            }
        }
    }

    #[test]
    fn red_fastest_order() {
        // r 축만 반전하는 LUT
        let n = 2;
        let txt = "LUT_3D_SIZE 2\n1 0 0\n0 0 0\n1 1 0\n0 1 0\n1 0 1\n0 0 1\n1 1 1\n0 1 1\n";
        let l = Lut::parse(txt).unwrap();
        assert_eq!(l.size(), n);
        let o = l.sample([0.25, 0.0, 1.0]);
        assert!((o[0] - 0.75).abs() < 1e-5 && o[1].abs() < 1e-5 && (o[2] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn adjust_identity_and_exposure() {
        let a = Adjust::default();
        let c = [0.3, 0.5, 0.7];
        let o = a.apply(c);
        for i in 0..3 {
            assert!((o[i] - c[i]).abs() < 1e-4);
        }
        let up = Adjust { exposure: 1.0, ..Default::default() }.apply([0.4, 0.4, 0.4]);
        assert!(up[0] > 0.5 && up[0] < 0.6, "{up:?}"); // 1 스톱 ≈ 감마 공간 ×1.37
        assert!(bake(None, Some(&a), None).is_none());
    }

    #[test]
    fn rejects_broken_files() {
        assert!(Lut::parse("LUT_3D_SIZE 2\n0 0 0\n").is_err());
        assert!(Lut::parse("hello").is_err());
    }
}
