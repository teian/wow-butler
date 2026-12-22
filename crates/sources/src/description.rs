//! HTML/Markdown description conversion — ported from
//! `lib/sources/description.dart`.

use std::collections::HashSet;
use std::sync::OnceLock;

use regex::{Captures, Regex};
use wow_butler_core::models::{AddonDetails, GameFlavor};

use crate::api_client::{html_to_text, plain_text};

#[derive(Default)]
pub struct DescriptionInput<'a> {
    pub html: Option<&'a str>,
    pub markdown: Option<&'a str>,
    pub screenshots: Vec<String>,
    pub category: Option<String>,
    /// `None` means unknown; `Some(vec![])` means explicitly no flavors.
    pub flavors: Option<Vec<GameFlavor>>,
}

/// Build addon details from HTML or Markdown. Non-blank Markdown wins over
/// HTML. Headings are dropped, bullets become features, and other blocks
/// become paragraphs.
pub fn details_from_description(input: DescriptionInput<'_>) -> AddonDetails {
    let DescriptionInput {
        html,
        markdown,
        screenshots,
        category,
        flavors,
    } = input;
    let mut blocks = Vec::new();
    let mut images = screenshots;

    if let Some(markdown) = markdown.filter(|markdown| !markdown.trim().is_empty()) {
        images.extend(image_urls(markdown));
        for block in blank_line_re().split(markdown) {
            blocks.extend(markdown_block(block));
        }
    } else if let Some(html) = html.filter(|html| !html.trim().is_empty()) {
        images.extend(image_urls(html));
        let without_headings = heading_re().replace_all(html, "\n");
        blocks.extend(
            html_to_text(&without_headings)
                .split('\n')
                .map(str::to_string),
        );
    }

    let mut paragraphs = Vec::new();
    let mut features = Vec::new();
    for raw in blocks {
        let line = raw.trim();
        if let Some(bullet) = bullet_text(line) {
            let text = bullet.trim();
            if utf16_len(text) >= 3 && features.len() < 8 {
                features.push(clip(text, 180));
            }
        } else if utf16_len(line) >= 20 && paragraphs.len() < 4 {
            paragraphs.push(clip(line, 700));
        }
    }

    let mut seen = HashSet::new();
    let screenshots = images
        .into_iter()
        .filter(|url| seen.insert(url.clone()))
        .take(10)
        .collect();
    AddonDetails {
        paragraphs,
        features,
        screenshots,
        category,
        flavors,
    }
}

fn blank_line_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\n\s*\n").expect("static blank-line regex"))
}

fn bullet_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:[-*+•]|\d+[.)])\s+(.*)$").expect("static bullet regex"))
}

fn bullet_text(line: &str) -> Option<&str> {
    bullet_re()
        .captures(line)?
        .get(1)
        .map(|capture| capture.as_str())
}

fn markdown_block(block: &str) -> Vec<String> {
    let lines: Vec<String> = block
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with('|'))
        .map(markdown_inline)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() {
        return lines;
    }
    if lines.iter().all(|line| bullet_text(line).is_some()) {
        return lines;
    }

    let prose = lines
        .iter()
        .filter(|line| bullet_text(line).is_none())
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    let mut result = vec![prose];
    result.extend(lines.into_iter().filter(|line| bullet_text(line).is_some()));
    result
}

fn markdown_inline(line: &str) -> String {
    let image = Regex::new(r"!\[[^\]]*\]\([^)]*\)").expect("static markdown image regex");
    let link = Regex::new(r"\[([^\]]*)\]\([^)]*\)").expect("static markdown link regex");
    let formatting = Regex::new(r"[*_`]{1,3}").expect("static formatting regex");
    let text = image.replace_all(line, "");
    let text = link.replace_all(&text, |captures: &Captures<'_>| {
        captures
            .get(1)
            .map(|capture| capture.as_str().to_string())
            .unwrap_or_default()
    });
    let text = formatting.replace_all(&text, "");
    plain_text(&text, 1 << 20)
}

fn heading_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<h[1-6][^>]*>.*?</h[1-6]>").expect("static heading regex"))
}

fn image_urls(text: &str) -> Vec<String> {
    let markdown =
        Regex::new(r"!\[[^\]]*\]\((https?://[^)\s]+)").expect("static markdown image URL regex");
    let html = Regex::new(r#"(?i)<img[^>]+src=["'](https?://[^"']+)["']"#)
        .expect("static HTML image URL regex");
    markdown
        .captures_iter(text)
        .chain(html.captures_iter(text))
        .filter_map(|captures| captures.get(1).map(|capture| capture.as_str().to_string()))
        .filter(|url| {
            let lower = url.to_lowercase();
            !lower.contains("shields.io")
                && !lower.contains("badge")
                && !lower.ends_with(".svg")
                && !lower.contains("patreon")
        })
        .collect()
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn clip(text: &str, max: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.len() <= max {
        return text.to_string();
    }
    format!("{}…", String::from_utf16_lossy(&units[..max]).trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_paragraphs_features_and_screenshots_match_flutter() {
        let details = details_from_description(DescriptionInput {
            markdown: Some(
                "\n# Baganator\n![Build](https://img.shields.io/badge/build-passing.svg)\n\nFasst alle Taschen in einer Ansicht zusammen oder trennt sie nach\nKategorien. Siehe [Wiki](https://example.org).\n\n## Features\n- Einzel- und **Kategorieansicht**\n- Suche über alle Charaktere\n\n![Screenshot](https://cdn.example.org/shot1.png)\n",
            ),
            ..Default::default()
        });
        assert_eq!(
            details.paragraphs,
            [
                "Fasst alle Taschen in einer Ansicht zusammen oder trennt sie nach Kategorien. Siehe Wiki."
            ]
        );
        assert_eq!(
            details.features,
            ["Einzel- und Kategorieansicht", "Suche über alle Charaktere"]
        );
        assert_eq!(details.screenshots, ["https://cdn.example.org/shot1.png"]);
    }

    #[test]
    fn html_headings_lists_and_screenshots_match_flutter() {
        let details = details_from_description(DescriptionInput {
            html: Some(
                "<h2>Overview</h2><p>Shows Mythic+ scores in tooltips and the group finder.</p><ul><li>Scores</li><li>Raid progress</li></ul><img src=\"https://cdn.example.org/a.jpg\">",
            ),
            screenshots: vec!["https://media.example.org/b.png".to_string()],
            ..Default::default()
        });
        assert_eq!(
            details.paragraphs,
            ["Shows Mythic+ scores in tooltips and the group finder."]
        );
        assert_eq!(details.features, ["Scores", "Raid progress"]);
        assert_eq!(
            details.screenshots,
            [
                "https://media.example.org/b.png",
                "https://cdn.example.org/a.jpg"
            ]
        );
    }

    #[test]
    fn markdown_wins_and_limits_are_enforced() {
        let long_paragraph = "x".repeat(701);
        let long_bullet = "y".repeat(181);
        let markdown = format!(
            "{long_paragraph}\n\n- {long_bullet}\n- second feature\n- third feature\n- fourth feature\n- fifth feature\n- sixth feature\n- seventh feature\n- eighth feature\n- ninth feature"
        );
        let details = details_from_description(DescriptionInput {
            markdown: Some(&markdown),
            html: Some("This HTML paragraph must not be used at all."),
            screenshots: (0..12)
                .map(|index| format!("https://cdn.example.org/{index}.png"))
                .chain(["https://cdn.example.org/0.png".to_string()])
                .collect(),
            category: Some("Interface".to_string()),
            flavors: Some(Vec::new()),
        });
        assert_eq!(details.paragraphs.len(), 1);
        assert_eq!(utf16_len(&details.paragraphs[0]), 701);
        assert!(details.paragraphs[0].ends_with('…'));
        assert_eq!(details.features.len(), 8);
        assert_eq!(utf16_len(&details.features[0]), 181);
        assert_eq!(details.screenshots.len(), 10);
        assert_eq!(details.category.as_deref(), Some("Interface"));
        assert_eq!(details.flavors, Some(Vec::new()));
    }

    #[test]
    fn badge_images_are_filtered_and_markdown_images_come_first() {
        let details = details_from_description(DescriptionInput {
            html: Some(
                "<img src=\"https://img.shields.io/a.png\"><img src=\"https://cdn.example.org/badge.png\"><img src=\"https://cdn.example.org/a.svg\"><img src=\"https://patreon.com/a.png\"><img src=\"https://cdn.example.org/html.png\">",
            ),
            ..Default::default()
        });
        assert_eq!(details.screenshots, ["https://cdn.example.org/html.png"]);

        let details = details_from_description(DescriptionInput {
            markdown: Some("![a](https://cdn.example.org/md.png)"),
            html: Some("<img src=\"https://cdn.example.org/html.png\">"),
            ..Default::default()
        });
        assert_eq!(details.screenshots, ["https://cdn.example.org/md.png"]);
    }
}
