//! Single source of truth for host runtime identity, viewport metrics, and media decoder caps.

/// Truthful media container and codec capabilities shared across JS and native decoders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecoderCaps {
    pub h264_mp4: bool,
    pub aac_mp4: bool,
    pub webm: bool,
    pub vp9: bool,
    pub av01: bool,
    pub opus: bool,
}

impl Default for DecoderCaps {
    fn default() -> Self {
        Self {
            h264_mp4: true,
            aac_mp4: true,
            webm: false,
            vp9: false,
            av01: false,
            opus: false,
        }
    }
}

impl DecoderCaps {
    fn parse_mime(mime: &str) -> Option<(String, Option<Vec<String>>)> {
        let mut parts = mime.split(';');
        let essence = parts.next()?.trim().to_ascii_lowercase();
        if essence.is_empty() || !essence.contains('/') {
            return None;
        }
        let mut codecs: Option<Vec<String>> = None;
        for param in parts {
            let trimmed = param.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((k, v)) = trimmed.split_once('=') else {
                continue;
            };
            if k.trim().eq_ignore_ascii_case("codecs") {
                let unquoted = v.trim().trim_matches('"').trim_matches('\'');
                let list: Vec<String> = unquoted
                    .split(',')
                    .map(|c| c.trim().to_ascii_lowercase())
                    .filter(|c| !c.is_empty())
                    .collect();
                codecs = Some(list);
            }
        }
        Some((essence, codecs))
    }

    fn is_codec_supported(&self, essence: &str, codec: &str) -> bool {
        let is_video_mp4 = matches!(essence, "video/mp4" | "application/mp4");
        let is_audio_mp4 = matches!(essence, "audio/mp4" | "video/mp4" | "application/mp4");
        let is_video_webm = essence == "video/webm";
        let is_audio_webm = matches!(essence, "audio/webm" | "video/webm");

        if codec == "avc1"
            || codec.starts_with("avc1.")
            || codec == "avc3"
            || codec.starts_with("avc3.")
            || codec == "h264"
        {
            return is_video_mp4 && self.h264_mp4;
        }
        if codec == "mp4a" || codec.starts_with("mp4a.40") || codec == "aac" {
            return is_audio_mp4 && self.aac_mp4;
        }
        if codec == "vp9"
            || codec.starts_with("vp9.")
            || codec == "vp09"
            || codec.starts_with("vp09.")
        {
            return self.vp9 && (is_video_webm || is_video_mp4);
        }
        if codec == "av01" || codec.starts_with("av01.") || codec == "av1" {
            return self.av01 && (is_video_webm || is_video_mp4);
        }
        if codec == "opus" {
            return self.opus && (is_audio_webm || is_audio_mp4);
        }
        false
    }

    /// Evaluates whether a MIME type (and optional `codecs="..."` parameter) can be decoded.
    pub fn can_decode_mime(&self, mime: &str) -> bool {
        !self.can_play_type(mime).is_empty()
    }

    /// Returns HTMLMediaElement `canPlayType()` truth: `"probably"`, `"maybe"`, or `""`.
    pub fn can_play_type(&self, mime: &str) -> &'static str {
        let Some((essence, codecs)) = Self::parse_mime(mime) else {
            return "";
        };
        let container_ok = match essence.as_str() {
            "video/mp4" | "application/mp4" => self.h264_mp4 || self.aac_mp4,
            "audio/mp4" => self.aac_mp4,
            "video/webm" => self.webm && (self.vp9 || self.av01 || self.opus),
            "audio/webm" => self.webm && self.opus,
            _ => false,
        };
        if !container_ok {
            return "";
        }
        match codecs {
            Some(list) => {
                if list.is_empty() {
                    return "";
                }
                if list.iter().all(|c| self.is_codec_supported(&essence, c)) {
                    "probably"
                } else {
                    ""
                }
            }
            None => "maybe",
        }
    }
}

/// Host environment identity, hardware metrics, viewport state, and decoder capabilities.
#[derive(Clone, Debug, PartialEq)]
pub struct HostEnv {
    pub version: String,
    pub arch: String,
    pub hardware_concurrency: u32,
    pub language: String,
    pub device_pixel_ratio: f64,
    pub scroll_x: f64,
    pub scroll_y: f64,
    pub decoder_caps: DecoderCaps,
}

impl Default for HostEnv {
    fn default() -> Self {
        Self::detect()
    }
}

impl HostEnv {
    /// Detects runtime identity and CPU parallelism from the host OS and crate metadata.
    pub fn detect() -> Self {
        let hw = std::thread::available_parallelism()
            .map(|n| u32::try_from(n.get()).unwrap_or(u32::MAX))
            .unwrap_or(1)
            .max(1);
        Self {
            version: env!("CARGO_PKG_VERSION").to_string(),
            arch: std::env::consts::ARCH.to_string(),
            hardware_concurrency: hw,
            language: detect_host_language(),
            device_pixel_ratio: 1.0,
            scroll_x: 0.0,
            scroll_y: 0.0,
            decoder_caps: DecoderCaps::default(),
        }
    }

    /// Canonical `navigator.platform` string derived from host OS and `self.arch`.
    pub fn platform(&self) -> String {
        let os_label = match std::env::consts::OS {
            "linux" => "Linux",
            "macos" => "MacIntel",
            "windows" => "Win32",
            other => other,
        };
        format!("{os_label} {}", self.arch)
    }

    /// Canonical `User-Agent` shared identically across HTTP requests and `navigator.userAgent`.
    pub fn user_agent(&self) -> String {
        format!(
            "Mozilla/5.0 (X11; Linux {}; rv:134.0) Gecko/20100101 Firefox/134.0 BlindBrowser/{}",
            self.arch, self.version
        )
    }

    /// Language fallback chain derived from `self.language`.
    pub fn languages(&self) -> Vec<String> {
        let lang = self.language.trim();
        if lang.is_empty() {
            return vec!["en-US".to_string(), "en".to_string()];
        }
        let mut out = vec![lang.to_string()];
        if let Some((base, _)) = lang.split_once('-') {
            if !base.is_empty() && base != lang {
                out.push(base.to_string());
            }
        }
        out
    }
}

fn detect_host_language() -> String {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(raw) = std::env::var(key) {
            let head = raw.split('.').next().unwrap_or("").split('@').next().unwrap_or("").trim();
            if head.is_empty()
                || head.eq_ignore_ascii_case("C")
                || head.eq_ignore_ascii_case("POSIX")
            {
                continue;
            }
            let tag = head.replace('_', "-");
            if let Some((lang, region)) = tag.split_once('-') {
                return format!(
                    "{}-{}",
                    lang.to_ascii_lowercase(),
                    region.to_ascii_uppercase()
                );
            }
            return tag.to_ascii_lowercase();
        }
    }
    "en-US".to_string()
}
