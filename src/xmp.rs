//! XMP 사이드카(파일명.xmp) 읽기/쓰기.
//! Lightroom/Bridge 관례를 따른다: xmp:Rating 1..5, 탈락 = -1, 채택 = xmp:Label "Select".
//! 색 라벨이 있으면 xmp:Label 은 색 이름(Red…)이 우선한다. 키워드는 dc:subject.

use crate::model::{Flag, Label, Marks};
use std::path::{Path, PathBuf};

pub fn sidecar_path(media: &Path) -> PathBuf {
    media.with_extension("xmp")
}

/// 사이드카에서 별점/플래그를 읽는다. 없거나 못 읽으면 기본값.
pub fn read(media: &Path) -> Marks {
    let mut m = Marks::default();
    let Ok(text) = std::fs::read_to_string(sidecar_path(media)) else { return m };
    if let Some(r) = attr(&text, "xmp:Rating") {
        match r.trim().parse::<i32>() {
            Ok(-1) => m.flag = Flag::Reject,
            Ok(v) if (1..=5).contains(&v) => m.rating = v as u8,
            _ => {}
        }
    }
    if let Some(l) = attr(&text, "xmp:Label") {
        if l == "Select" && m.flag == Flag::None {
            m.flag = Flag::Pick;
        }
        m.label = Label::from_xmp(&l);
    }
    m.keywords = keywords(&text);
    m
}

/// <dc:subject><rdf:Bag><rdf:li>키워드</rdf:li>…
fn keywords(text: &str) -> Vec<String> {
    let Some(i) = text.find("<dc:subject>") else { return vec![] };
    let Some(j) = text[i..].find("</dc:subject>") else { return vec![] };
    let block = &text[i..i + j];
    let mut out = vec![];
    let mut rest = block;
    while let Some(a) = rest.find("<rdf:li>") {
        let r = &rest[a + 8..];
        let Some(b) = r.find("</rdf:li>") else { break };
        let k = unesc(r[..b].trim());
        if !k.is_empty() && !out.contains(&k) {
            out.push(k);
        }
        rest = &r[b..];
    }
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
fn unesc(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
}

fn subject_block(k: &[String]) -> String {
    if k.is_empty() {
        return String::new();
    }
    let lis: String = k.iter().map(|w| format!("<rdf:li>{}</rdf:li>", esc(w))).collect();
    format!("<dc:subject><rdf:Bag>{lis}</rdf:Bag></dc:subject>")
}

/// 기존 사이드카의 키워드 블록을 바꾸거나 넣는다.
fn set_keywords(text: &mut String, k: &[String]) -> bool {
    if let Some(i) = text.find("<dc:subject>") {
        if let Some(j) = text[i..].find("</dc:subject>") {
            text.replace_range(i..i + j + "</dc:subject>".len(), &subject_block(k));
            return true;
        }
        return false;
    }
    if k.is_empty() {
        return true;
    }
    let Some(i) = text.find("<rdf:Description") else { return false };
    let Some(end) = text[i..].find('>').map(|e| i + e) else { return false };
    if !text[i..end].contains("xmlns:dc=") {
        text.insert_str(i + "<rdf:Description".len(), " xmlns:dc=\"http://purl.org/dc/elements/1.1/\"");
        return set_keywords(text, k);
    }
    if text[..end].ends_with('/') {
        // <rdf:Description … /> → <rdf:Description …>키워드</rdf:Description>
        text.replace_range(end - 1..end + 1, &format!(">{}</rdf:Description>", subject_block(k)));
    } else {
        text.insert_str(end + 1, &subject_block(k));
    }
    true
}

/// `name="value"` 또는 `<name>value</name>` 형태 모두 지원하는 아주 단순한 파서.
fn attr(text: &str, name: &str) -> Option<String> {
    let key = format!("{name}=\"");
    if let Some(i) = text.find(&key) {
        let rest = &text[i + key.len()..];
        return rest.find('"').map(|j| rest[..j].to_string());
    }
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let i = text.find(&open)? + open.len();
    let j = text[i..].find(&close)? + i;
    Some(text[i..j].to_string())
}

/// 사이드카를 쓴다. 기존 파일이 있으면 Rating/Label 속성만 교체하고 나머지는 보존한다.
pub fn write(media: &Path, marks: &Marks) -> std::io::Result<()> {
    let path = sidecar_path(media);
    let rating = match marks.flag {
        Flag::Reject => -1,
        _ => marks.rating as i32,
    };
    let label = match (marks.label, marks.flag) {
        (Some(l), _) => l.xmp(),
        (None, Flag::Pick) => "Select",
        _ => "",
    };

    if let Ok(mut text) = std::fs::read_to_string(&path) {
        let ok_r = replace_attr(&mut text, "xmp:Rating", &rating.to_string());
        let ok_l = replace_attr(&mut text, "xmp:Label", label);
        let ok_k = set_keywords(&mut text, &marks.keywords);
        if ok_r && ok_l && ok_k {
            return std::fs::write(&path, text);
        }
        // 구조가 예상과 다르면 안전하게 새로 쓴다(기존 파일은 .bak 로 보존).
        let _ = std::fs::copy(&path, path.with_extension("xmp.bak"));
    }
    let body = format!(
        r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Sense Cull">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmp:Rating="{rating}"
    xmp:Label="{label}">{subject}</rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>
"#,
        subject = subject_block(&marks.keywords)
    );
    std::fs::write(&path, body)
}

fn replace_attr(text: &mut String, name: &str, value: &str) -> bool {
    let key = format!("{name}=\"");
    if let Some(i) = text.find(&key) {
        let start = i + key.len();
        if let Some(len) = text[start..].find('"') {
            text.replace_range(start..start + len, value);
            return true;
        }
    }
    // 속성이 없으면 rdf:Description 여는 태그에 추가
    if let Some(i) = text.find("<rdf:Description") {
        let insert_at = i + "<rdf:Description".len();
        text.insert_str(insert_at, &format!(" {name}=\"{value}\""));
        if !text.contains("xmlns:xmp=") {
            text.insert_str(insert_at, " xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"");
        }
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let dir = std::env::temp_dir().join(format!("sc_xmp_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("A001.MP4");
        let m = Marks { rating: 4, flag: Flag::Pick, ..Default::default() };
        write(&f, &m).unwrap();
        let r = read(&f);
        assert_eq!(r.rating, 4);
        assert_eq!(r.flag, Flag::Pick);
        let m2 = Marks { flag: Flag::Reject, ..Default::default() };
        write(&f, &m2).unwrap();
        assert_eq!(read(&f).flag, Flag::Reject);
        // 라벨·키워드
        let m3 = Marks { rating: 3, label: Some(Label::Green), keywords: vec!["인터뷰".into(), "B롤 & 드론".into()], ..Default::default() };
        write(&f, &m3).unwrap();
        let r = read(&f);
        assert_eq!(r.label, Some(Label::Green));
        assert_eq!(r.keywords, m3.keywords);
        // 다른 프로그램이 쓴 self-closing 사이드카에 키워드 넣기
        std::fs::write(sidecar_path(&f), r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="2" xmp:CreatorTool="LR"/></rdf:RDF></x:xmpmeta>"#).unwrap();
        write(&f, &m3).unwrap();
        let r = read(&f);
        assert_eq!((r.rating, r.label, r.keywords.len()), (3, Some(Label::Green), 2));
        assert!(std::fs::read_to_string(sidecar_path(&f)).unwrap().contains("CreatorTool"));
        let m4 = Marks { rating: 3, ..Default::default() };
        write(&f, &m4).unwrap();
        assert!(read(&f).keywords.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }
}
