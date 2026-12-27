use wasm_bindgen::JsCast;
use desktop_ipc_types::{LocalSettings, ThemePref, compute_island_glass_vars};

pub fn apply_theme_and_glass(settings: &LocalSettings) {
    let Some(win) = web_sys::window() else { return };
    let Some(doc) = win.document() else { return };
    let Some(root) = doc.document_element() else { return };

    match settings.theme {
        ThemePref::Light | ThemePref::Dark => {
            let _ = root.set_attribute("data-theme", settings.theme.as_str());
        }
        ThemePref::System => {
            let _ = root.remove_attribute("data-theme");
        }
    }

    if let Ok(el) = root.dyn_into::<web_sys::HtmlElement>() {
        let style = el.style();
        let dark = settings.theme == ThemePref::Dark
            || (settings.theme == ThemePref::System && prefers_dark(&win));
        let vars = compute_island_glass_vars(&settings.island, dark);

        let _ = style.set_property("--island-pill-a", &format!("{:.3}", vars.pill_alpha));
        let _ = style.set_property("--island-exp-a", &format!("{:.3}", vars.expanded_alpha));
        let _ = style.set_property("--glass-veil-a", &format!("{:.3}", vars.veil_pill_alpha));
        let _ = style.set_property(
            "--glass-veil-exp-a",
            &format!("{:.3}", vars.veil_expanded_alpha),
        );
        let _ = style.set_property(
            "--glass-veil",
            &format!("rgba(255, 255, 255, {:.3})", vars.veil_pill_alpha),
        );
        let _ = style.set_property(
            "--island-pill-w",
            &format!("{}px", settings.island.collapsed_width),
        );
        let _ = style.set_property(
            "--island-pill-h",
            &format!("{}px", settings.island.collapsed_height),
        );
        let _ = style.set_property(
            "--island-exp-w",
            &format!("{}px", settings.island.expanded_width),
        );
    }
}

fn prefers_dark(win: &web_sys::Window) -> bool {
    win.match_media("(prefers-color-scheme: dark)")
        .ok()
        .flatten()
        .is_some_and(|m| m.matches())
}
