//! Logos of the services the island points to (see res/brands/LICENSE.txt).

use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::ID2D1SvgDocument;

use crate::config::Rgba;
use crate::layout::RectF;
use crate::ui::painter::Painter;

macro_rules! brands {
    ($($name:ident $file:literal),* $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum Brand { $($name),* }

        impl Brand {
            #[cfg(test)]
            const ALL: &[Brand] = &[$(Brand::$name),*];

            fn svg(self) -> &'static str {
                match self { $(Brand::$name => include_str!(concat!("../../res/brands/", $file, ".svg"))),* }
            }
        }
    };
}

brands! {
    ChatGpt "chatgpt", Claude "claude", Gemini "gemini", Perplexity "perplexity", Copilot "copilot", Grok "grok", DeepSeek "deepseek",
    MetaAi "metaai", Mistral "mistral", Qwen "qwen", Kimi "kimi", NotebookLm "notebooklm", Poe "poe", HuggingFace "huggingface",
    YouTube "youtube", YouTubeMusic "youtubemusic",
}

/// The logos drawn so far, ready to be drawn again. One-coloured ones take
/// the text's colour. The last of the key: all in that one colour.
#[derive(Default)]
pub struct Brands(HashMap<(Brand, Rgba, bool), Option<ID2D1SvgDocument>>);

impl Brands {
    pub fn draw(&mut self, p: &mut Painter, brand: Brand, r: RectF) {
        let c = p.theme.text;
        let ready = self.0.entry((brand, c, false)).or_insert_with(|| {
            let svg = brand.svg().replace("currentColor", &format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2));
            p.load_svg(&svg).inspect_err(|e| crate::log::debug(&format!("logo {brand:?}: {e}"))).ok()
        });
        if let Some(doc) = ready {
            p.svg(doc, r);
        }
    }

    /// The logo all in `c`, as a tab's icon is while another tab is open.
    pub fn draw_plain(&mut self, p: &mut Painter, brand: Brand, r: RectF, c: Rgba) {
        let ready = self.0.entry((brand, c, true)).or_insert_with(|| {
            p.load_svg(&in_one_colour(brand.svg(), c)).inspect_err(|e| crate::log::debug(&format!("logo {brand:?}: {e}"))).ok()
        });
        if let Some(doc) = ready {
            p.svg(doc, r);
        }
    }
}

/// `svg` with every fill turned into `c`.
fn in_one_colour(svg: &str, c: Rgba) -> String {
    let to = format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2);
    // The colour's own see-through goes on the whole drawing.
    let svg = svg.replacen("<svg", &format!("<svg opacity=\"{:.3}\"", c.3 as f32 / 255.0), 1);
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg.as_str();
    while let Some(at) = rest.find("fill=\"") {
        let from = at + 6;
        let Some(len) = rest[from..].find('"') else { break };
        out.push_str(&rest[..from]);
        // "none" stays: it is a hole, not a colour.
        out.push_str(if &rest[from..from + len] == "none" { "none" } else { &to });
        rest = &rest[from + len..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::painter::shot;

    #[test]
    fn a_logo_in_one_colour_keeps_its_holes() {
        let svg = r##"<svg><path fill="#D97757" d="M0 0"/><path fill="none" d="M1 1"/><path fill="currentColor"/></svg>"##;
        let grey = in_one_colour(svg, Rgba(0x80, 0x90, 0xA0, 0xFF));
        assert_eq!(grey, r##"<svg opacity="1.000"><path fill="#8090a0" d="M0 0"/><path fill="none" d="M1 1"/><path fill="#8090a0"/></svg>"##);
        assert_eq!(in_one_colour("<svg/>", Rgba(0, 0, 0, 0x80)), r#"<svg opacity="0.502"/>"#);
    }

    #[test]
    fn windows_can_draw_every_logo() {
        const SIZE: u32 = 48;
        let dev = shot::device();
        for b in Brand::ALL {
            let px = shot::drawn(&dev, (SIZE, SIZE), 1.0, (0, 0), Rgba(0, 0, 0, 0), |p| {
                assert!(p.load_svg(b.svg()).is_ok(), "{b:?}");
                Brands::default().draw(p, *b, RectF { x: 0.0, y: 0.0, w: SIZE as f32, h: SIZE as f32 });
            });
            let covered = px.chunks_exact(4).filter(|p| p[3] > 128).count();
            assert!(covered > (SIZE * SIZE / 10) as usize, "{b:?}: {covered}");
        }
    }
}
