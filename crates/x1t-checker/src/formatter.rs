use crate::inspector::strip_urls;
use chrono::{DateTime, Datelike, Timelike};
use std::collections::BTreeSet;
use x1t_core::checker_types::{CheckerResult, StreamInfo};
use x1t_core::Result;

const ENGLISH_MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const THAI_MONTHS: [&str; 12] = [
    "มกราคม",
    "กุมภาพันธ์",
    "มีนาคม",
    "เมษายน",
    "พฤษภาคม",
    "มิถุนายน",
    "กรกฎาคม",
    "สิงหาคม",
    "กันยายน",
    "ตุลาคม",
    "พฤศจิกายน",
    "ธันวาคม",
];

fn thai_country_name(code: &str) -> Option<&'static str> {
    match code {
        "TH" => Some("ไทย"),
        "US" => Some("สหรัฐอเมริกา"),
        "GB" => Some("สหราชอาณาจักร"),
        "JP" => Some("ญี่ปุ่น"),
        "KR" => Some("เกาหลีใต้"),
        "CN" => Some("จีน"),
        "TW" => Some("ไต้หวัน"),
        "HK" => Some("ฮ่องกง"),
        "SG" => Some("สิงคโปร์"),
        "MY" => Some("มาเลเซีย"),
        "ID" => Some("อินโดนีเซีย"),
        "VN" => Some("เวียดนาม"),
        "PH" => Some("ฟิลิปปินส์"),
        "IN" => Some("อินเดีย"),
        "AU" => Some("ออสเตรเลีย"),
        "CA" => Some("แคนาดา"),
        "BR" => Some("บราซิล"),
        "MX" => Some("เม็กซิโก"),
        "DE" => Some("เยอรมนี"),
        "FR" => Some("ฝรั่งเศส"),
        "ES" => Some("สเปน"),
        "IT" => Some("อิตาลี"),
        "RU" => Some("รัสเซีย"),
        "TR" => Some("ตุรกี"),
        "AE" => Some("สหรัฐอาหรับเอมิเรตส์"),
        "SA" => Some("ซาอุดีอาระเบีย"),
        "EG" => Some("อียิปต์"),
        "NG" => Some("ไนจีเรีย"),
        "ZA" => Some("แอฟริกาใต้"),
        "AR" => Some("อาร์เจนตินา"),
        "CL" => Some("ชิลี"),
        "CO" => Some("โคลอมเบีย"),
        "PE" => Some("เปรู"),
        "NZ" => Some("นิวซีแลนด์"),
        "CH" => Some("สวิตเซอร์แลนด์"),
        "NL" => Some("เนเธอร์แลนด์"),
        "SE" => Some("สวีเดน"),
        "NO" => Some("นอร์เวย์"),
        "DK" => Some("เดนมาร์ก"),
        "FI" => Some("ฟินแลนด์"),
        "PL" => Some("โปแลนด์"),
        "PT" => Some("โปรตุเกส"),
        "GR" => Some("กรีซ"),
        "IE" => Some("ไอร์แลนด์"),
        "IL" => Some("อิสราเอล"),
        "PK" => Some("ปากีสถาน"),
        "BD" => Some("บังกลาเทศ"),
        "LK" => Some("ศรีลังกา"),
        "MM" => Some("เมียนมา"),
        "KH" => Some("กัมพูชา"),
        "LA" => Some("ลาว"),
        "NP" => Some("เนปาล"),
        _ => None,
    }
}

fn translate_note(note: &str, lang: &str) -> String {
    if lang != "th" {
        return note.to_string();
    }
    if let Some(rest) = note.strip_prefix("Web page: ") {
        return format!("หน้าเว็บ: {rest}");
    }
    if let Some(rest) = note.strip_prefix("Mobile API: ") {
        return format!("Mobile API: {rest}");
    }
    match note {
        "Best public HEVC tier is below the original resolution; the 1080p/60fps original may require authenticated creator data." => {
            "HEVC สูงสุดที่เปิดเผยต่อสาธารณะต่ำกว่าความละเอียดต้นฉบับ; ไฟล์ 1080p/60fps อาจต้องใช้ cookies ของเจ้าของบัญชี".into()
        }
        "No HEVC stream was exposed in public data." => {
            "ไม่พบสตรีม HEVC ในข้อมูลสาธารณะ".into()
        }
        "Best public HEVC tier is below 60fps; the 60fps original may require authenticated creator data." => {
            "HEVC สูงสุดที่เปิดเผยต่ำกว่า 60fps; ไฟล์ 60fps อาจต้องใช้ cookies ของเจ้าของบัญชี".into()
        }
        "Mobile API data unavailable; downloads, original size and source may be incomplete." => {
            "ไม่สามารถดึงข้อมูลจาก Mobile API; ยอดดาวน์โหลด ขนาดต้นฉบับ และแหล่งที่มาอาจไม่ครบ".into()
        }
        "Original dimensions may reflect the browser stream, not the upload." => {
            "ขนาดต้นฉบับอาจเป็นของสตรีมเบราว์เซอร์ ไม่ใช่ไฟล์อัปโหลดจริง".into()
        }
        "VQ score is missing or TikTok reported it as unscored." => {
            "ไม่พบคะแนน VQ หรือ TikTok ยังไม่ให้คะแนน".into()
        }
        other => other.to_string(),
    }
}

fn translate_grade<'a>(grade: &'a str, lang: &str) -> &'a str {
    if lang == "en" {
        match grade {
            "excellent" => "Excellent",
            "good" => "Good",
            "fair" => "Fair",
            "poor" => "Needs attention",
            _ => grade,
        }
    } else {
        match grade {
            "excellent" => "ยอดเยี่ยม",
            "good" => "ดี",
            "fair" => "พอใช้",
            "poor" => "ควรปรับปรุง",
            _ => grade,
        }
    }
}

fn translate_issue<'a>(issue: &'a str, lang: &str) -> &'a str {
    if lang == "en" {
        match issue {
            "no_hevc" => "No HEVC stream in public data",
            "hevc_below_original" => "HEVC is below the original resolution",
            "hevc_below_60fps" => "HEVC is below 60fps",
            "low_hevc_bitrate" => "HEVC bitrate is very low for its resolution",
            "low_vq" => "VQ score is below 65",
            "very_low_vq" => "VQ score is below 50",
            _ => issue,
        }
    } else {
        match issue {
            "no_hevc" => "ไม่พบสตรีม HEVC ในข้อมูลสาธารณะ",
            "hevc_below_original" => "HEVC ต่ำกว่าความละเอียดต้นฉบับ",
            "hevc_below_60fps" => "HEVC ต่ำกว่า 60fps",
            "low_hevc_bitrate" => "Bitrate ของ HEVC ต่ำมากเมื่อเทียบกับความละเอียด",
            "low_vq" => "คะแนน VQ ต่ำกว่า 65",
            "very_low_vq" => "คะแนน VQ ต่ำกว่า 50",
            _ => issue,
        }
    }
}

struct Labels {
    title: &'static str,
    stats: &'static str,
    views: &'static str,
    likes: &'static str,
    comments: &'static str,
    favorites: &'static str,
    shares: &'static str,
    downloads: &'static str,
    info: &'static str,
    id: &'static str,
    source: &'static str,
    region: &'static str,
    shadowban: &'static str,
    quality: &'static str,
    browser: &'static str,
    phone: &'static str,
    original: &'static str,
    vq: &'static str,
    health: &'static str,
    categories: &'static str,
    notes: &'static str,
    footer: &'static str,
    unknown: &'static str,
    download_unavailable: &'static str,
    links: &'static str,
    download_fallback: &'static str,
    health_note: &'static str,
    browser_source: &'static str,
    mobile_source: &'static str,
    shadow_no: &'static str,
    shadow_yes: &'static str,
    shadow_review: &'static str,
}

fn labels_for(lang: &str) -> Labels {
    if lang == "en" {
        Labels {
            title: "📹 VIDEO • ANALYTICS",
            stats: "📊 Statistics",
            views: "Views",
            likes: "Likes",
            comments: "Comments",
            favorites: "Favorites",
            shares: "Shares",
            downloads: "Downloads",
            info: "ℹ️ Information",
            id: "ID",
            source: "Source",
            region: "Region",
            shadowban: "Shadow ban",
            quality: "⭐ Quality",
            browser: "Browser",
            phone: "Phone",
            original: "Original",
            vq: "VQ Score",
            health: "🩺 Video health",
            categories: "🏷 Categories",
            notes: "⚠️ Notes",
            footer: "⚡ X1T Checker | Analytics & Quality Checker",
            unknown: "Unknown",
            download_unavailable: "Download count unavailable",
            links: "🔗 Links",
            download_fallback: "watermarked file",
            health_note: "Public-data heuristic",
            browser_source: "Browser",
            mobile_source: "Mobile",
            shadow_no: "No",
            shadow_yes: "Yes",
            shadow_review: "Under review",
        }
    } else {
        Labels {
            title: "📹 วิเคราะห์วิดีโอ",
            stats: "📊 สถิติ",
            views: "วิว",
            likes: "ถูกใจ",
            comments: "ความคิดเห็น",
            favorites: "บันทึก",
            shares: "แชร์",
            downloads: "ดาวน์โหลด",
            info: "ℹ️ ข้อมูล",
            id: "ไอดี",
            source: "แหล่งที่มา",
            region: "ภูมิภาค",
            shadowban: "แชโดว์แบน",
            quality: "⭐ คุณภาพ",
            browser: "เบราว์เซอร์",
            phone: "มือถือ",
            original: "ต้นฉบับ",
            vq: "คะแนน VQ",
            health: "🩺 สุขภาพวิดีโอ",
            categories: "🏷 หมวดหมู่",
            notes: "⚠️ หมายเหตุ",
            footer: "⚡ X1T Checker | ตรวจสอบและวิเคราะห์วิดีโอ TikTok",
            unknown: "ไม่ทราบ",
            download_unavailable: "ไม่มีข้อมูลยอดดาวน์โหลด",
            links: "🔗 ลิงก์",
            download_fallback: "ไฟล์ติดลายน้ำ",
            health_note: "ประเมินจากข้อมูลสาธารณะ (heuristic)",
            browser_source: "เบราว์เซอร์",
            mobile_source: "มือถือ",
            shadow_no: "ไม่",
            shadow_yes: "ใช่",
            shadow_review: "กำลังตรวจสอบ",
        }
    }
}

/// Format an integer count into compact `K` / `M` / `B` suffix notation.
pub fn format_count(number: u64) -> String {
    if number < 1_000 {
        return number.to_string();
    }
    for (suffix, divisor) in [("B", 1_000_000_000.0), ("M", 1_000_000.0), ("K", 1_000.0)] {
        if (number as f64) >= divisor {
            let compact = (number as f64) / divisor;
            let raw = format!("{compact:.1}");
            let trimmed = raw.trim_end_matches('0').trim_end_matches('.');
            return format!("{trimmed}{suffix}");
        }
    }
    number.to_string()
}

/// Format an ISO-8601 date string into Thai or English human-readable form.
pub fn format_date(value: Option<&str>, lang: &str) -> String {
    let labels = labels_for(lang);
    let Some(raw) = value.filter(|s| !s.is_empty()) else {
        return labels.unknown.to_string();
    };
    let Ok(parsed) = DateTime::parse_from_rfc3339(raw) else {
        return raw.to_string();
    };
    let months = if lang == "en" {
        &ENGLISH_MONTHS
    } else {
        &THAI_MONTHS
    };
    let month_idx = (parsed.month().saturating_sub(1) as usize).min(11);
    format!(
        "{} {} {}, {:02}:{:02}:{:02}",
        parsed.day(),
        months[month_idx],
        parsed.year(),
        parsed.hour(),
        parsed.minute(),
        parsed.second()
    )
}

/// Format duration seconds as `M:SS`.
pub fn format_duration(seconds: Option<u64>) -> String {
    let Some(secs) = seconds.filter(|&s| s > 0) else {
        return "0:00".into();
    };
    let minutes = secs / 60;
    let remainder = secs % 60;
    format!("{minutes}:{remainder:02}")
}

fn format_bitrate(stream: Option<&StreamInfo>) -> String {
    let Some(stream) = stream else {
        return "N/A".into();
    };
    let Some(mbps) = stream.bitrate_mbps else {
        return "N/A".into();
    };
    match stream.bitrate_mb_per_s {
        Some(mb_s) => format!("{mbps:.2} Mbps ({mb_s:.2} MB/s)"),
        None => format!("{mbps:.2} Mbps"),
    }
}

fn format_size(stream: Option<&StreamInfo>) -> String {
    match stream.and_then(|s| s.size_mb) {
        Some(mb) => format!("{mb:.1} MB"),
        None => "N/A".into(),
    }
}

fn format_stream_line(stream: Option<&StreamInfo>) -> String {
    let Some(s) = stream else {
        return "N/A".into();
    };
    format!(
        "{} • {} • {} • {}",
        s.resolution,
        format_bitrate(Some(s)),
        s.codec,
        format_size(Some(s))
    )
}

fn region_display(result: &CheckerResult, lang: &str) -> String {
    let info = &result.information;
    let code = info.region.to_ascii_uppercase();
    let name = if lang == "th" {
        thai_country_name(&code).unwrap_or(info.region_name.as_str())
    } else {
        info.region_name.as_str()
    };
    if !info.region_flag.is_empty() && !name.is_empty() && name != "Unknown" {
        return format!("{} {name}", info.region_flag);
    }
    if !name.is_empty() {
        return name.to_string();
    }
    if !info.region.is_empty() {
        return info.region.clone();
    }
    labels_for(lang).unknown.to_string()
}

/// Serialize a [`CheckerResult`] to JSON, optionally stripping stream CDN URLs and indenting.
pub fn format_json(result: &CheckerResult, include_urls: bool, pretty: bool) -> Result<String> {
    let mut owned;
    let target = if include_urls {
        result
    } else {
        owned = result.clone();
        strip_urls(&mut owned);
        &owned
    };
    if pretty {
        Ok(serde_json::to_string_pretty(target)?)
    } else {
        Ok(serde_json::to_string(target)?)
    }
}

/// Render a [`CheckerResult`] as Thai (`"th"`) or English (`"en"`) formatted text.
pub fn format_text(result: &CheckerResult, include_urls: bool, lang: &str) -> String {
    let lang = if lang == "en" { "en" } else { "th" };
    let labels = labels_for(lang);
    let info = &result.information;
    let stats = &result.statistics;
    let quality = &result.quality;
    let health = &result.health;

    let mut lines = vec![
        labels.title.to_string(),
        String::new(),
        format!(
            "🎵 {} 🗓 {}",
            info.author.nickname,
            format_date(info.created_at.as_deref(), lang)
        ),
    ];
    if !info.caption.is_empty() {
        lines.push(info.caption.clone());
    }
    if !info.music_title.is_empty() {
        lines.push(format!(
            "🎵 {} • {}",
            info.music_title,
            format_duration(info.duration_seconds)
        ));
    }

    // Statistics
    lines.push(String::new());
    lines.push(labels.stats.to_string());
    lines.push(format!(
        "• 👁 {} {}",
        format_count(stats.views),
        labels.views
    ));
    lines.push(format!(
        "• ❤️ {} {}",
        format_count(stats.likes),
        labels.likes
    ));
    lines.push(format!(
        "• 💬 {} {}",
        format_count(stats.comments),
        labels.comments
    ));
    lines.push(format!(
        "• 🔖 {} {}",
        format_count(stats.favorites),
        labels.favorites
    ));
    lines.push(format!(
        "• 🔁 {} {}",
        format_count(stats.shares),
        labels.shares
    ));
    lines.push(format!(
        "• ⬇️ {} {}",
        format_count(stats.downloads),
        labels.downloads
    ));
    if !stats.downloads_available {
        lines.push(format!("  ({})", labels.download_unavailable));
    }

    // Information
    let source_text = match info.source.as_str() {
        "Browser" => labels.browser_source,
        "Mobile" => labels.mobile_source,
        _ => labels.unknown,
    };
    let shadow_text = match info.shadowban.as_str() {
        "No" => labels.shadow_no,
        "Yes" => labels.shadow_yes,
        "Under review" => labels.shadow_review,
        _ => labels.unknown,
    };
    lines.push(String::new());
    lines.push(labels.info.to_string());
    lines.push(format!("• 🆔 {} | {}", labels.id, info.id));
    lines.push(format!("• 📥 {} | {source_text}", labels.source));
    lines.push(format!(
        "• 📍 {} | {}",
        labels.region,
        region_display(result, lang)
    ));
    lines.push(format!("• 🚫 {} | {shadow_text}", labels.shadowban));

    // Quality
    lines.push(String::new());
    lines.push(labels.quality.to_string());
    lines.push(format!(
        "• 🌐 {} | {}",
        labels.browser,
        quality
            .browser
            .as_ref()
            .map(|s| s.resolution.as_str())
            .unwrap_or("N/A")
    ));
    let phone_res = quality
        .phone
        .as_ref()
        .map(|s| s.resolution.as_str())
        .unwrap_or("N/A");
    let phone_suffix = if quality
        .phone
        .as_ref()
        .is_some_and(|p| p.source == "download")
    {
        format!(" ({})", labels.download_fallback)
    } else {
        String::new()
    };
    lines.push(format!("• 📱 {} | {phone_res}{phone_suffix}", labels.phone));
    if quality.play_addr_bytevc1.is_empty() {
        lines.push("• 🧬 play_addr_bytevc1 | N/A".into());
    } else {
        for stream in &quality.play_addr_bytevc1 {
            lines.push(format!(
                "• 🧬 play_addr_bytevc1 | {}",
                format_stream_line(Some(stream))
            ));
        }
    }
    match (quality.original.width, quality.original.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => {
            lines.push(format!("• 🖼 {} | {w}x{h}", labels.original));
        }
        _ => lines.push(format!("• 🖼 {} | N/A", labels.original)),
    }
    let vq = quality
        .vq_score
        .map(|v| format!("{v:.2}"))
        .unwrap_or_else(|| "N/A".into());
    lines.push(format!("• ⭐ {} | {vq}", labels.vq));

    if include_urls {
        let mut link_lines = Vec::new();
        let candidates = [
            (labels.browser, quality.browser.as_ref()),
            (labels.phone, quality.phone.as_ref()),
            ("HEVC", quality.play_addr_bytevc1.first()),
        ];
        for (lbl, stream) in candidates {
            if let Some(first_url) = stream.and_then(|s| s.urls.as_ref()).and_then(|u| u.first()) {
                link_lines.push(format!("  • {lbl}: {first_url}"));
            }
        }
        if !link_lines.is_empty() {
            lines.push(format!("• {}", labels.links));
            lines.extend(link_lines);
        }
    }

    // Health
    lines.push(String::new());
    lines.push(labels.health.to_string());
    lines.push(format!(
        "• {}/100 ({})",
        health.score,
        translate_grade(&health.grade, lang)
    ));
    if health.issues.is_empty() {
        lines.push(format!("• {}", labels.health_note));
    } else {
        for issue in &health.issues {
            lines.push(format!("• {}", translate_issue(issue, lang)));
        }
    }

    // Categories
    lines.push(String::new());
    lines.push(labels.categories.to_string());
    if result.categories.is_empty() {
        lines.push(format!("• {}", labels.unknown));
    } else {
        for cat in &result.categories {
            lines.push(format!("• {cat}"));
        }
    }

    // Notes / Warnings (deduplicated preserving order)
    let mut seen = BTreeSet::new();
    let mut notes = Vec::new();
    for raw in result.warnings.iter().chain(quality.notes.iter()) {
        let translated = translate_note(raw, lang);
        if seen.insert(translated.clone()) {
            notes.push(translated);
        }
    }
    if !notes.is_empty() {
        lines.push(String::new());
        lines.push(labels.notes.to_string());
        for note in notes {
            lines.push(format!("• {note}"));
        }
    }

    lines.push(String::new());
    lines.push(labels.footer.to_string());
    lines.join("\n")
}
