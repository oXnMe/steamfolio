#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::Result;
use gpui_kit::component::TitleBar;
use gpui_kit::{
    px, size, AppContext as _, AssetSource, Bounds, Global, QuitMode, SharedString, TaskExt as _,
    WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use std::borrow::Cow;
use std::sync::Arc;
use steamfolio::config::get_data_dir;
use steamfolio::service::SteamCateService;
use steamfolio::single_instance::{
    acquire_gui_single_instance, LocalIpcEvent, SingleInstanceAcquire, SingleInstanceGuard,
};
use steamfolio::ui::theme::apply_steamfolio_theme;
use steamfolio::ui::{install_app_menus_and_keybindings, SteamFolioApp};
use steamfolio::web;

struct SingleInstanceGlobal(#[allow(dead_code)] SingleInstanceGuard);
impl Global for SingleInstanceGlobal {}

gpui_kit::assets::icon_assets!(ExtraIcons, [Pencil, Merge, HardDriveUpload]);

struct SteamFolioAssets;

impl AssetSource for SteamFolioAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        if let Ok(Some(bytes)) = ExtraIcons.load(path) {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut out = gpui_kit::assets::Assets.list(path)?;
        if let Ok(extra) = ExtraIcons.list(path) {
            out.extend(extra);
        }
        Ok(out)
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let is_mcp_stdio = args.iter().any(|a| a == "--mcp" || a == "mcp");

    // Headless MCP stdio mode (no GPU / no GUI window, pure JSON-RPC 2.0 over stdin/stdout)
    // Intentionally NOT restricted by the GUI single-instance lock so AI IDEs can connect
    // over stdio even while the desktop GUI is open!
    if is_mcp_stdio {
        let service = Arc::new(SteamCateService::new(None)?);
        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?,
        );
        return runtime.block_on(steamfolio::mcp::run_stdio_server(service));
    }

    // 0. Enforce single GUI instance BEFORE opening SQLite / HTTP server / GPU window.
    //    If another GUI instance is already running, wake & focus its window and exit cleanly!
    let data_dir = get_data_dir(None);
    let mut instance_guard = match acquire_gui_single_instance(&data_dir)? {
        SingleInstanceAcquire::Acquired(guard) => guard,
        SingleInstanceAcquire::AlreadyRunning => return Ok(()),
    };
    let ipc_rx = instance_guard.take_ipc_receiver();

    // 1. Initialize core service & Tokio async runtime
    // GUI mode uses `new_lazy` so frame 1 paints in < 40ms while snapshot loads asynchronously!
    let service = Arc::new(SteamCateService::new_lazy(Some(&data_dir))?);
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?,
    );

    // 2. Initialize hot-reloadable Streamable HTTP MCP server manager (default off; live toggleable)
    let mcp_manager = Arc::new(web::McpHttpManager::new(
        Arc::clone(&service),
        Arc::clone(&runtime),
    ));
    let mcp_cfg = service.get_config().mcp;
    let _ = mcp_manager.sync_config(mcp_cfg.http_enabled, mcp_cfg.http_port);

    // 3. Launch Native GPU-Accelerated GPUI Desktop Window
    gpui_kit::application()
        .with_assets(SteamFolioAssets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            // Keep OS kernel lock alive for the entire lifetime of the GUI process
            cx.set_global(SingleInstanceGlobal(instance_guard));
            gpui_kit::init(cx);
            apply_steamfolio_theme(cx);
            let init_lang = steamfolio::i18n::UiLang::from_code(&service.get_config().language);
            install_app_menus_and_keybindings(init_lang, cx);

            let bounds = Bounds::centered(None, size(px(1380.0), px(880.0)), cx);
            let window_background = {
                #[cfg(target_os = "macos")]
                {
                    WindowBackgroundAppearance::Blurred
                }
                #[cfg(target_os = "windows")]
                {
                    WindowBackgroundAppearance::MicaBackdrop
                }
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                {
                    WindowBackgroundAppearance::Opaque
                }
            };
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(1000.0), px(660.0))),
                window_background,
                ..TitleBar::window_options()
            };

            let svc = Arc::clone(&service);
            let rt = Arc::clone(&runtime);
            let mcp_mgr = Arc::clone(&mcp_manager);
            gpui_kit::open_window(options, cx, move |window, cx| {
                if let Some(rx) = ipc_rx {
                    let svc_ipc = Arc::clone(&svc);
                    window
                        .spawn(cx, async move |cx| {
                            let bg = cx.background_executor().clone();
                            let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
                            loop {
                                let rx_c = std::sync::Arc::clone(&rx);
                                let event = bg
                                    .spawn(async move {
                                        rx_c.lock().ok().and_then(|g| g.recv().ok())
                                    })
                                    .await;
                                let Some(event) = event else {
                                    break;
                                };
                                match event {
                                    LocalIpcEvent::ActivateWindow => {
                                        let ok = cx
                                            .update(|window, cx| {
                                                cx.activate(true);
                                                window.activate_window();
                                            })
                                            .is_ok();
                                        if !ok {
                                            break;
                                        }
                                    }
                                    LocalIpcEvent::McpDiskSync(tool_name) => {
                                        // Reload config & SQLite snapshot off-thread, then push into
                                        // the same debounced live-sync channel used by HTTP MCP —
                                        // updating the UI silently without stealing window focus!
                                        let svc_reload = Arc::clone(&svc_ipc);
                                        bg.spawn(async move {
                                            let _ = svc_reload.reload_from_disk();
                                            svc_reload.notify_mcp_change(&tool_name);
                                        })
                                        .await;
                                    }
                                }
                            }
                        })
                        .detach();
                }
                cx.new(|cx| SteamFolioApp::new(svc, rt, mcp_mgr, window, cx))
            })
            .detach_and_log_err(cx);

            cx.activate(true);
        });

    Ok(())
}
