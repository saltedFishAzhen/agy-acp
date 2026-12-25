use crate::modules;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
#[cfg(not(target_os = "android"))]
use tauri::{
    image::Image,
    tray::{MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter, Manager,
};
#[cfg(all(not(target_os = "android"), not(target_os = "macos")))]
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::MouseButton,
};

static MINI_VIEW_ACTIVE: AtomicBool = AtomicBool::new(false);
static MINI_VIEW_PINNED: AtomicBool = AtomicBool::new(false);
static LAST_BLUR_TIME: AtomicI64 = AtomicI64::new(0);
pub fn is_mini_view_active() -> bool {
    MINI_VIEW_ACTIVE.load(Ordering::Relaxed)
}

pub fn is_mini_view_pinned() -> bool {
    MINI_VIEW_PINNED.load(Ordering::Relaxed)
}

pub fn set_mini_view_active(active: bool) {
    MINI_VIEW_ACTIVE.store(active, Ordering::Relaxed);
}

pub fn set_mini_view_pinned(pinned: bool) {
    MINI_VIEW_PINNED.store(pinned, Ordering::Relaxed);
}

pub fn record_blur() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    LAST_BLUR_TIME.store(now, Ordering::Relaxed);
}

pub fn is_recent_blur() -> bool {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let last = LAST_BLUR_TIME.load(Ordering::Relaxed);
    (now - last) < 300
}

pub fn ensure_mini_window(app: &tauri::AppHandle) -> Result<tauri::WebviewWindow, String> {
    #[cfg(target_os = "android")]
    {
        let _ = app;
        return Err("Android 不支持 mini 窗口".to_string());
    }

    #[cfg(not(target_os = "android"))]
    {
        if let Some(window) = app.get_webview_window("mini") {
            return Ok(window);
        }

        let window_config = app
            .config()
            .app
            .windows
            .iter()
            .find(|w| w.label == "mini")
            .cloned()
            .ok_or_else(|| "未在 tauri.conf.json 中找到 label 为 'mini' 的窗口配置".to_string())?;

        let window = tauri::WebviewWindowBuilder::from_config(app, &window_config)
            .map_err(|e| format!("构建 mini 窗口失败: {}", e))?
            .build()
            .map_err(|e| format!("启动 mini 窗口失败: {}", e))?;

        Ok(window)
    }
}

pub fn hide_mini_window(app: &tauri::AppHandle) {
    #[cfg(target_os = "android")]
    {
        let _ = app;
    }

    #[cfg(not(target_os = "android"))]
    {
        if let Some(window) = app.get_webview_window("mini") {
            let _ = window.hide();
        }
        set_mini_view_active(false);

        #[cfg(target_os = "macos")]
        {
            if let Some(main) = app.get_webview_window("main") {
                let is_open =
                    main.is_visible().unwrap_or(false) || main.is_minimized().unwrap_or(false);
                if is_open {
                    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
                }
            }
        }
    }
}

#[cfg(not(target_os = "android"))]
fn find_target_monitor(
    app: &tauri::AppHandle,
    window: &tauri::WebviewWindow,
    rect: Option<&tauri::Rect>,
) -> (f64, f64, f64, f64, f64) {
    let monitors = app.available_monitors().unwrap_or_default();

    // 1. 若提供了托盘物理/逻辑位置，首选包含该位置的显示器
    if let Some(r) = rect {
        for m in &monitors {
            let pos = m.position();
            let sz = m.size();
            let sf = m.scale_factor();
            let (px, py) = match r.position {
                tauri::Position::Physical(p) => (p.x as f64, p.y as f64),
                tauri::Position::Logical(p) => (p.x * sf, p.y * sf),
            };
            let left = pos.x as f64;
            let top = pos.y as f64;
            let right = left + sz.width as f64;
            let bottom = top + sz.height as f64;

            if px >= left && px <= right && py >= top && py <= bottom {
                return (left, top, sz.width as f64, sz.height as f64, sf);
            }
        }

        // 若因托盘边缘或自动隐藏任务栏未能精确包含，选取距托盘坐标几何中心最近的显示器
        if let Some(best) = monitors.iter().min_by_key(|m| {
            let pos = m.position();
            let sz = m.size();
            let sf = m.scale_factor();
            let (px, py) = match r.position {
                tauri::Position::Physical(p) => (p.x as f64, p.y as f64),
                tauri::Position::Logical(p) => (p.x * sf, p.y * sf),
            };
            let center_x = pos.x as f64 + sz.width as f64 / 2.0;
            let center_y = pos.y as f64 + sz.height as f64 / 2.0;
            let dx = px - center_x;
            let dy = py - center_y;
            (dx * dx + dy * dy) as i64
        }) {
            let pos = best.position();
            let sz = best.size();
            return (
                pos.x as f64,
                pos.y as f64,
                sz.width as f64,
                sz.height as f64,
                best.scale_factor(),
            );
        }
    }

    // 2. 无托盘坐标时（如从主控制台导航栏/快捷菜单呼出），优先继承主控制台当前所在的副屏/主屏
    if let Some(main_win) = app.get_webview_window("main") {
        if let Ok(Some(m)) = main_win.current_monitor() {
            let pos = m.position();
            let sz = m.size();
            return (
                pos.x as f64,
                pos.y as f64,
                sz.width as f64,
                sz.height as f64,
                m.scale_factor(),
            );
        }
    }

    // 3. 回退至迷你窗口自身所在显示器或系统主显示器
    if let Ok(Some(m)) = window.current_monitor() {
        let pos = m.position();
        let sz = m.size();
        return (
            pos.x as f64,
            pos.y as f64,
            sz.width as f64,
            sz.height as f64,
            m.scale_factor(),
        );
    }

    if let Ok(Some(m)) = app.primary_monitor() {
        let pos = m.position();
        let sz = m.size();
        return (
            pos.x as f64,
            pos.y as f64,
            sz.width as f64,
            sz.height as f64,
            m.scale_factor(),
        );
    }

    (0.0, 0.0, 1920.0, 1080.0, 1.0)
}

pub fn handle_tray_click(app: &tauri::AppHandle, rect: Option<tauri::Rect>) {
    #[cfg(target_os = "android")]
    {
        let _ = (app, rect);
    }

    #[cfg(not(target_os = "android"))]
    {
        // 1. 最近失焦防抖过滤：若由于点击托盘导致窗口刚失去焦点 (<300ms)，视作自然关闭，避免误重开抖动
        if is_recent_blur() {
            return;
        }

        if is_mini_view_active() {
            hide_mini_window(app);
            return;
        }

        // 2. 唤醒并呈现 mini 悬浮窗（完全独立于主控制台窗口）
        let window = match ensure_mini_window(app) {
            Ok(w) => w,
            Err(e) => {
                tracing::error!("[Tray] 无法获取或重建 mini 悬浮窗: {}", e);
                return;
            }
        };

        const MINI_WIDTH: f64 = 360.0;
        const MINI_HEIGHT: f64 = 360.0;

        let (mon_x, mon_y, mon_w, mon_h, scale_factor) =
            find_target_monitor(app, &window, rect.as_ref());

        let physical_w = MINI_WIDTH * scale_factor;
        let physical_h = MINI_HEIGHT * scale_factor;

        let (mut win_x, mut win_y) = if let Some(r) = rect {
            let (tray_x, tray_y) = match r.position {
                tauri::Position::Physical(p) => (p.x as f64, p.y as f64),
                tauri::Position::Logical(p) => (p.x * scale_factor, p.y * scale_factor),
            };
            let (tray_w, tray_h) = match r.size {
                tauri::Size::Physical(s) => (s.width as f64, s.height as f64),
                tauri::Size::Logical(s) => (s.width * scale_factor, s.height * scale_factor),
            };

            // 水平居中对齐托盘图标
            let x = tray_x + (tray_w / 2.0) - (physical_w / 2.0);

            // 垂直定位：跨平台适配（判断处于屏幕上半部分如 macOS 顶部菜单栏/Linux 顶栏，还是下半部分如 Windows 底部任务栏）
            let y = if tray_y > mon_y + (mon_h / 2.0) {
                // Windows 底部任务栏 / Linux 底部 Dock：窗口向上弹出
                tray_y - physical_h - (4.0 * scale_factor)
            } else {
                // macOS 顶部菜单栏 / Windows 顶部任务栏：窗口向下弹出
                tray_y + tray_h + (4.0 * scale_factor)
            };

            (x, y)
        } else {
            // 无托盘坐标时，默认优雅居中于主屏顶部下方
            (
                mon_x + (mon_w - physical_w) / 2.0,
                mon_y + 40.0 * scale_factor,
            )
        };

        // 四边屏幕边缘安全吸附限制（留出 8px 边距）
        let margin = 8.0 * scale_factor;
        if win_x < mon_x + margin {
            win_x = mon_x + margin;
        }
        if win_x + physical_w > mon_x + mon_w - margin {
            win_x = mon_x + mon_w - physical_w - margin;
        }
        if win_y < mon_y + margin {
            win_y = mon_y + margin;
        }
        if win_y + physical_h > mon_y + mon_h - margin {
            win_y = mon_y + mon_h - physical_h - margin;
        }

        let _ = window.set_decorations(false);
        let _ = window.set_resizable(false);
        let _ = window.set_shadow(true);
        let _ = window.set_always_on_top(is_mini_view_pinned());
        let _ = window.set_size(tauri::Size::Logical(tauri::LogicalSize::new(
            MINI_WIDTH,
            MINI_HEIGHT,
        )));
        let _ = window.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(
            win_x as i32,
            win_y as i32,
        )));

        // macOS 专属策略：唤起 Mini 视窗时，始终切换为 Accessory 附属模式。
        // 关键点：当主控制台处于 Regular 模式（在后台、另一个桌面 Space、或已最小化到 Dock）时，
        // 若在 Regular 模式下直接调用 window.set_focus()，AppKit 的 activateIgnoringOtherApps:YES
        // 会将整个应用程序激活并将其所有可见窗口（包括主控制台）强制提至前台或触发跨 Space 跳转。
        // 切至 Accessory 模式后，系统仅将 Mini 独立呈现置顶，绝不干扰或强拉后台的主控制台。
        #[cfg(target_os = "macos")]
        {
            let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
        }

        let _ = window.show();
        let _ = window.set_focus();
        set_mini_view_active(true);
        let _ = app.emit("tray://show-mini-view", ());
    }
}

#[cfg(not(target_os = "android"))]
pub fn create_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    #[cfg(target_os = "android")]
    {
        let _ = app;
        return Ok(());
    }

    #[cfg(not(target_os = "android"))]
    {
        #[cfg(not(target_os = "macos"))]
        let config = modules::load_app_config().unwrap_or_default();
        #[cfg(not(target_os = "macos"))]
        let texts = modules::i18n::get_tray_texts(&config.language);

        #[cfg(target_os = "macos")]
        let icon_bytes: &[u8] = include_bytes!("../../icons/tray-icon.png");
        #[cfg(not(target_os = "macos"))]
        let icon_bytes: &[u8] = include_bytes!("../../icons/icon.png");

        let img = image::load_from_memory(icon_bytes)
            .map_err(|e| {
                tauri::Error::Io(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    e.to_string(),
                ))
            })?
            .to_rgba8();
        let (width, height) = img.dimensions();
        let icon = Image::new_owned(img.into_raw(), width, height);

        #[cfg(all(not(target_os = "android"), not(target_os = "macos")))]
        let menu = {
            let show_i = MenuItem::with_id(app, "show", &texts.show_window, true, None::<&str>)?;
            let mini_i = MenuItem::with_id(app, "mini_view", &texts.mini_view, true, None::<&str>)?;
            let lightweight_i = CheckMenuItem::with_id(
                app,
                "toggle_lightweight",
                &texts.lightweight_mode,
                true,
                config.lightweight_mode,
                None::<&str>,
            )?;
            let quit_i = MenuItem::with_id(app, "quit", &texts.quit, true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            Menu::with_items(app, &[&show_i, &mini_i, &lightweight_i, &sep, &quit_i])?
        };

        #[cfg(target_os = "macos")]
        let builder = TrayIconBuilder::with_id("main")
            .icon(icon)
            .tooltip("Agy ACP")
            .icon_as_template(true);

        #[cfg(not(target_os = "macos"))]
        let builder = TrayIconBuilder::with_id("main")
            .menu(&menu)
            .icon(icon)
            .tooltip("Agy ACP")
            .icon_as_template(false)
            .show_menu_on_left_click(false);

        let _ = builder
            .on_tray_icon_event(|tray, event| match event {
                TrayIconEvent::Click {
                    #[cfg(not(target_os = "macos"))]
                    button,
                    #[cfg(target_os = "macos")]
                        button: _,
                    button_state,
                    rect,
                    ..
                } => {
                    #[cfg(target_os = "macos")]
                    let should_handle = button_state == MouseButtonState::Up;
                    #[cfg(not(target_os = "macos"))]
                    let should_handle =
                        button == MouseButton::Left && button_state == MouseButtonState::Up;

                    if should_handle {
                        let app = tray.app_handle();
                        let click_action = crate::modules::load_app_config()
                            .map(|c| c.tray_click_action)
                            .unwrap_or_else(|_| "mini".to_string());

                        if click_action == "main" {
                            #[cfg(target_os = "windows")]
                            {
                                let app_handle = app.clone();
                                crate::modules::lightweight::defer_on_main_thread(app, move || {
                                    hide_mini_window(&app_handle);
                                    let _ = crate::modules::lightweight::exit_lightweight_mode(
                                        &app_handle,
                                    );
                                    let _ = app_handle.emit("tray://show-window", ());
                                });
                            }
                            #[cfg(not(target_os = "windows"))]
                            {
                                hide_mini_window(app);
                                let _ = crate::modules::lightweight::exit_lightweight_mode(app);
                                let _ = app.emit("tray://show-window", ());
                            }
                        } else {
                            handle_tray_click(app, Some(rect));
                        }
                    }
                }
                _ => {}
            })
            .on_menu_event(move |app, event| {
                let app_handle = app.clone();
                match event.id().as_ref() {
                    "show" => {
                        #[cfg(target_os = "windows")]
                        {
                            let deferred_handle = app_handle.clone();
                            crate::modules::lightweight::defer_on_main_thread(
                                &app_handle,
                                move || {
                                    let _ = modules::lightweight::exit_lightweight_mode(
                                        &deferred_handle,
                                    );
                                    set_mini_view_active(false);
                                    let _ = deferred_handle.emit("tray://show-window", ());
                                },
                            );
                        }
                        #[cfg(not(target_os = "windows"))]
                        {
                            let _ = modules::lightweight::exit_lightweight_mode(&app_handle);
                            set_mini_view_active(false);
                            let _ = app_handle.emit("tray://show-window", ());
                        }
                    }
                    "mini_view" => {
                        handle_tray_click(&app_handle, None);
                    }
                    "toggle_lightweight" => {
                        tauri::async_runtime::spawn(async move {
                            match modules::config::update_app_config(|config| {
                                config.lightweight_mode = !config.lightweight_mode;
                            }) {
                                Ok(config) => {
                                    modules::logger::log_info(&format!(
                                        "Lightweight mode toggled to {}",
                                        config.lightweight_mode
                                    ));
                                    let _ = app_handle.emit("config://updated", ());
                                }
                                Err(e) => {
                                    modules::logger::log_error(&format!(
                                        "Failed to toggle lightweight mode: {}",
                                        e
                                    ));
                                }
                            }
                        });
                    }
                    "quit" => {
                        #[cfg(target_os = "linux")]
                        crate::linux_display_guard::mark_user_initiated_exit();

                        let app_handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            tracing::info!("[Tray] 退出网关触发，开始清理服务与端口...");

                            let state =
                                app_handle.state::<crate::commands::proxy::ProxyServiceState>();
                            let cf_state = app_handle
                                .state::<crate::commands::cloudflared::CloudflaredState>();

                            let _ = tokio::time::timeout(
                                std::time::Duration::from_millis(500),
                                cf_state.stop(),
                            )
                            .await;

                            if let Ok(mut lock) = tokio::time::timeout(
                                std::time::Duration::from_millis(1000),
                                state.admin_server.write(),
                            )
                            .await
                            {
                                if let Some(admin) = lock.take() {
                                    admin.stop().await;
                                }
                            }

                            if let Ok(mut lock) = tokio::time::timeout(
                                std::time::Duration::from_millis(1000),
                                state.instance.write(),
                            )
                            .await
                            {
                                if let Some(inst) = lock.take() {
                                    inst.axum_server.set_running(false).await;
                                    inst.axum_server.stop();
                                }
                            }

                            crate::proxy::acp::shutdown().await;
                            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                            crate::proxy::signature_cache::flush_on_exit();
                            std::process::exit(0);
                        });
                    }
                    _ => {}
                }
            })
            .build(app)?;

        Ok(())
    }
}

/// Refresh tray menu labels and check states after config or language changes.
pub fn update_tray_menus(app: &tauri::AppHandle) {
    #[cfg(target_os = "android")]
    {
        let _ = app;
    }

    #[cfg(not(target_os = "android"))]
    {
        #[cfg(target_os = "linux")]
        if crate::linux_display_guard::is_display_disconnected() {
            return;
        }

        #[cfg(not(target_os = "macos"))]
        {
            let config = modules::load_app_config().unwrap_or_default();
            let texts = modules::i18n::get_tray_texts(&config.language);
            if let (Ok(show_i), Ok(mini_i), Ok(lightweight_i), Ok(quit_i), Ok(sep)) = (
                MenuItem::with_id(app, "show", &texts.show_window, true, None::<&str>),
                MenuItem::with_id(app, "mini_view", &texts.mini_view, true, None::<&str>),
                CheckMenuItem::with_id(
                    app,
                    "toggle_lightweight",
                    &texts.lightweight_mode,
                    true,
                    config.lightweight_mode,
                    None::<&str>,
                ),
                MenuItem::with_id(app, "quit", &texts.quit, true, None::<&str>),
                PredefinedMenuItem::separator(app),
            ) {
                if let Ok(menu) =
                    Menu::with_items(app, &[&show_i, &mini_i, &lightweight_i, &sep, &quit_i])
                {
                    if let Some(tray) = app.tray_by_id("main") {
                        let _ = tray.set_menu(Some(menu));
                    }
                }
            }
        }
    }
}
