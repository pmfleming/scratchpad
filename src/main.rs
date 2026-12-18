#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use scratchpad::ScratchpadApp;
use scratchpad::app::app_paths;
use scratchpad::app::app_state::prepare_context_before_first_frame;
use scratchpad::app::platform;
use scratchpad::app::services::instance_broker::{ElectionResult, LaunchRequest, PrimaryInstance};
use scratchpad::app::services::session_store::SessionStore;
use scratchpad::app::services::settings_store::{
    DEFAULT_WINDOW_INNER_SIZE, MIN_WINDOW_INNER_SIZE, SettingsStore, WindowState,
};
use scratchpad::app::startup::StartupOptions;

fn main() -> eframe::Result<()> {
    let startup_action = scratchpad::app::startup::parse_startup_action_from_env();
    match &startup_action {
        scratchpad::app::startup::StartupAction::Help => {
            println!("{}", scratchpad::app::startup::USAGE_TEXT);
            return Ok(());
        }
        scratchpad::app::startup::StartupAction::Version => {
            println!("scratchpad {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        _ => {}
    }

    let startup_options = match &startup_action {
        scratchpad::app::startup::StartupAction::Run(options) => options.clone(),
        scratchpad::app::startup::StartupAction::Help
        | scratchpad::app::startup::StartupAction::Version => StartupOptions::default(),
    };
    let launch_request = LaunchRequest::from_startup_options(
        new_invocation_id().map_err(eframe::Error::AppCreation)?,
        startup_options.clone(),
    )
    .map_err(app_creation_error)?;
    let primary = match PrimaryInstance::elect(&app_paths::runtime_session_root(), &launch_request)
        .map_err(app_creation_error)?
    {
        ElectionResult::Primary(primary) => primary,
        ElectionResult::Forwarded => return Ok(()),
        ElectionResult::Rejected(reason) => {
            eprintln!("Scratchpad: {reason}");
            return Ok(());
        }
    };

    let legacy_root = app_paths::legacy_temp_root();
    let session_store = SessionStore::new(app_paths::runtime_session_root());
    let settings_store =
        SettingsStore::with_fallback(app_paths::runtime_settings_root(), legacy_root);
    let startup_settings = settings_store.load().ok().flatten().unwrap_or_default();

    let options = eframe::NativeOptions {
        viewport: viewport_builder_from_window_state(
            &startup_settings.ui.window_state,
            platform::capabilities(startup_settings.platform.profile),
        ),
        renderer: renderer_from_env(),
        // Keep bundled editor/icon fonts authoritative, discovering missing
        // scripts and color emoji from installed fonts on demand.
        system_font_fallback: true,
        persist_window: false,
        persistence_path: Some(session_store.root().join("eframe-state.ron")),
        ..Default::default()
    };

    scratchpad::app::diagnostics::window_trace::initialize();
    log::trace!(target: "scratchpad::window", "startup renderer={:?}", options.renderer);
    eframe::run_native(
        "Scratchpad",
        options,
        Box::new(move |cc| {
            let inbox = primary.start(&cc.egui_ctx)?;
            let mut app = ScratchpadApp::with_stores_and_runtime_startup(
                session_store,
                settings_store,
                startup_options,
            );
            app.attach_instance_broker(inbox);
            prepare_context_before_first_frame(&mut app, &cc.egui_ctx);
            cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
            Ok(Box::new(app))
        }),
    )
}

fn app_creation_error(error: std::io::Error) -> eframe::Error {
    eframe::Error::AppCreation(Box::new(error))
}

fn new_invocation_id() -> Result<u128, Box<dyn std::error::Error + Send + Sync>> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)?;
    Ok(u128::from_le_bytes(bytes))
}

fn renderer_from_env() -> eframe::Renderer {
    let renderer_override = std::env::var("SCRATCHPAD_RENDERER").ok();
    renderer_from_override(renderer_override.as_deref())
}

fn renderer_from_override(renderer_override: Option<&str>) -> eframe::Renderer {
    // Upstream eframe 0.37 supplies sleeping Wayland scheduling and nonblocking
    // Glow swaps. Keep WGPU as default and Glow as the Linux fallback.
    renderer_override
        .and_then(|value| value.parse().ok())
        .unwrap_or(eframe::Renderer::Wgpu)
}

fn viewport_builder_from_window_state(
    window_state: &WindowState,
    capabilities: platform::PlatformCapabilities,
) -> egui::ViewportBuilder {
    let mut viewport = egui::ViewportBuilder::default()
        // Hyprland matches this Wayland app ID as its window class.
        .with_app_id("scratchpad")
        .with_decorations(capabilities.use_native_decorations)
        // eframe hides the native window until its first paint. Do not add an
        // application-level hidden-frame gate: Wayland may defer those redraws.
        .with_maximized(window_state.maximized)
        .with_inner_size(window_state.inner_size.unwrap_or(DEFAULT_WINDOW_INNER_SIZE))
        .with_min_inner_size(MIN_WINDOW_INNER_SIZE);

    if let Some(icon) = scratchpad_window_icon() {
        viewport = viewport.with_icon(icon);
    }

    if let Some(position) = window_state.position {
        viewport = viewport.with_position(egui::pos2(position[0], position[1]));
    }

    viewport
}

fn scratchpad_window_icon() -> Option<egui::IconData> {
    let png_bytes = best_png_from_ico(include_bytes!("assets/Scratchpad.ico"))?;
    eframe::icon_data::from_png_bytes(png_bytes).ok()
}

const ICO_HEADER_LEN: usize = 6;
const ICO_DIRECTORY_ENTRY_LEN: usize = 16;
const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// The largest PNG image in an icon file; None if the file is malformed or
/// holds no PNG image.
fn best_png_from_ico(ico: &[u8]) -> Option<&[u8]> {
    let mut best_image: Option<(u32, &[u8])> = None;
    for index in 0..ico_image_count(ico)? {
        if let Some((area, image)) = ico_png_entry(ico, index)?
            && best_image.is_none_or(|(best_area, _)| area > best_area)
        {
            best_image = Some((area, image));
        }
    }
    best_image.map(|(_, image)| image)
}

/// The image count of an icon header whose whole directory is in `ico`.
fn ico_image_count(ico: &[u8]) -> Option<usize> {
    if ico.len() < ICO_HEADER_LEN
        || u16::from_le_bytes([ico[0], ico[1]]) != 0
        || u16::from_le_bytes([ico[2], ico[3]]) != 1
    {
        return None;
    }
    let image_count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let directory_len =
        ICO_HEADER_LEN.checked_add(image_count.checked_mul(ICO_DIRECTORY_ENTRY_LEN)?)?;
    (ico.len() >= directory_len).then_some(image_count)
}

/// Directory entry `index`'s pixel area and image, or `Some(None)` when the
/// image is not a PNG; None when the image lies outside `ico`.
fn ico_png_entry(ico: &[u8], index: usize) -> Option<Option<(u32, &[u8])>> {
    let entry_start = ICO_HEADER_LEN + index * ICO_DIRECTORY_ENTRY_LEN;
    let entry = &ico[entry_start..entry_start + ICO_DIRECTORY_ENTRY_LEN];
    let image_size = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
    let image_offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
    let image = ico.get(image_offset..image_offset.checked_add(image_size)?)?;
    let area = ico_dimension(entry[0]) * ico_dimension(entry[1]);
    Some(image.starts_with(PNG_SIGNATURE).then_some((area, image)))
}

/// An icon directory's width or height byte; 0 means 256 pixels.
fn ico_dimension(byte: u8) -> u32 {
    if byte == 0 { 256 } else { u32::from(byte) }
}

#[cfg(test)]
mod tests {
    use super::{renderer_from_override, viewport_builder_from_window_state};
    use scratchpad::app::{platform, services::settings_store::WindowState};

    #[test]
    fn startup_viewport_restores_geometry_without_a_hidden_frame_gate() {
        for maximized in [false, true] {
            let state = WindowState {
                inner_size: Some([980.0, 720.0]),
                position: Some([32.0, 48.0]),
                maximized,
            };
            let viewport = viewport_builder_from_window_state(
                &state,
                platform::capabilities(Default::default()),
            );
            assert_ne!(viewport.visible, Some(false));
            assert_eq!(viewport.maximized, Some(maximized));
            assert_eq!(viewport.inner_size, Some(eframe::egui::vec2(980.0, 720.0)));
            assert_eq!(viewport.position, Some(eframe::egui::pos2(32.0, 48.0)));
            assert_eq!(viewport.app_id.as_deref(), Some("scratchpad"));
        }
    }

    #[test]
    fn defaults_to_wgpu_without_a_recognized_override() {
        for renderer_override in [None, Some(""), Some("unknown")] {
            assert_eq!(
                renderer_from_override(renderer_override),
                eframe::Renderer::Wgpu
            );
        }
    }

    #[test]
    fn wgpu_can_be_selected_explicitly() {
        for value in ["wgpu", "WGPU", "Wgpu"] {
            assert_eq!(renderer_from_override(Some(value)), eframe::Renderer::Wgpu);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn glow_override_is_case_insensitive() {
        for value in ["glow", "GLOW", "Glow"] {
            assert_eq!(renderer_from_override(Some(value)), eframe::Renderer::Glow);
        }
    }

    /// An icon file with one directory entry per `(width byte, height
    /// byte, image)`, the images stored after the directory in order.
    fn icon_file(entries: &[(u8, u8, &[u8])]) -> Vec<u8> {
        let mut file = vec![0, 0, 1, 0];
        file.extend((entries.len() as u16).to_le_bytes());
        let mut offset = 6 + 16 * entries.len();
        for (width, height, image) in entries {
            file.extend([*width, *height, 0, 0, 1, 0, 32, 0]);
            file.extend((image.len() as u32).to_le_bytes());
            file.extend((offset as u32).to_le_bytes());
            offset += image.len();
        }
        for (_, _, image) in entries {
            file.extend_from_slice(image);
        }
        file
    }

    #[test]
    fn the_largest_png_image_of_an_icon_is_chosen() {
        let small: &[u8] = b"\x89PNG\r\n\x1a\nsmall";
        let large: &[u8] = b"\x89PNG\r\n\x1a\nlarge";
        let bitmap: &[u8] = b"BM bitmap";
        // A zero size byte means 256 pixels; bitmaps are never chosen.
        let file = icon_file(&[(32, 32, small), (0, 0, large), (255, 255, bitmap)]);
        assert_eq!(super::best_png_from_ico(&file), Some(large));
        let file = icon_file(&[(48, 48, large), (16, 16, small)]);
        assert_eq!(super::best_png_from_ico(&file), Some(large));
        assert_eq!(
            super::best_png_from_ico(&icon_file(&[(16, 16, bitmap)])),
            None
        );
        let bundled = super::best_png_from_ico(include_bytes!("assets/Scratchpad.ico"));
        assert!(bundled.is_some_and(|png| png.starts_with(super::PNG_SIGNATURE)));
    }

    #[test]
    fn a_malformed_icon_has_no_image() {
        let png: &[u8] = b"\x89PNG\r\n\x1a\npng";
        let valid = icon_file(&[(16, 16, png)]);
        assert!(super::best_png_from_ico(&valid).is_some());
        assert_eq!(super::best_png_from_ico(&valid[..5]), None);
        let mut not_an_icon = valid.clone();
        not_an_icon[2] = 2;
        assert_eq!(super::best_png_from_ico(&not_an_icon), None);
        // The directory runs past the end of the file.
        assert_eq!(super::best_png_from_ico(&valid[..12]), None);
        // The image runs past the end of the file.
        assert_eq!(super::best_png_from_ico(&valid[..valid.len() - 1]), None);
    }
}
