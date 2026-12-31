//! 설정 창. 창을 닫으면 프로세스가 끝나 메모리를 모두 돌려준다.
use crate::config::{Config, PermissionMode};
use crate::i18n::{Language, tr, trf};
use crate::icon;
use crate::proto::{Cmd, Snapshot, Status, ToUi};
use eframe::egui::*;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

const ACCENT: Color32 = Color32::from_rgb(204, 108, 72);

pub fn run() {
    let icon = eframe::icon_data::from_png_bytes(icon::WINDOW_PNG).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("Relay Tray")
            .with_inner_size([420.0, 640.0])
            .with_min_inner_size([380.0, 480.0])
            .with_maximize_button(false)
            .with_icon(icon),
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    let _ = eframe::run_native(
        "Relay Tray",
        options,
        Box::new(|cc| Ok(Box::new(Window::new(&cc.egui_ctx)))),
    );
}

struct Window {
    rx: Receiver<ToUi>,
    state: Option<Snapshot>,
    draft: Config,
    /// 아직 만지지 않았으면 None. 설치할 때 고른 등록 상태를 그대로 보여 준다.
    draft_autostart: Option<bool>,
    /// 세션이 열려 있어 한 번 더 확인받는 중인 명령
    confirm: Option<Cmd>,
    confirm_bypass: bool,
}

fn send(cmd: Cmd) {
    if let Ok(mut line) = serde_json::to_vec(&cmd) {
        line.push(b'\n');
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(&line).and_then(|()| out.flush());
    }
}

fn focus(ctx: &Context) {
    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(ViewportCommand::Focus);
}

impl Window {
    fn new(ctx: &Context) -> Self {
        style(ctx);
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if let Ok(msg) = serde_json::from_str(&line) {
                    // 최소화된 창은 그리지 않으므로 여기서 먼저 되돌린다.
                    if matches!(msg, ToUi::Focus | ToUi::Confirm(_)) {
                        focus(&ctx);
                    }
                    let _ = tx.send(msg);
                }
                ctx.request_repaint();
            }
            // 트레이가 끝나면 창도 닫는다.
            std::process::exit(0);
        });
        Self {
            rx,
            state: None,
            draft: Config::default(),
            draft_autostart: None,
            confirm: None,
            confirm_bypass: false,
        }
    }

    fn setup(&mut self, ui: &mut Ui, s: &Snapshot) {
        let mut autostart = self.draft_autostart.unwrap_or(s.autostart);
        ui.add_space(12.0);
        ui.label(RichText::new(tr!("처음 설정", "Set up")).size(24.0).strong());
        ui.label(
            RichText::new(tr!(
                "나중에 이 창에서 언제든 바꿀 수 있습니다.",
                "You can change these here at any time."
            ))
            .weak(),
        );
        ui.add_space(8.0);
        card(ui, |ui| {
            folder(ui, &mut self.draft);
            ui.label(
                RichText::new(tr!(
                    "원격 세션은 이 폴더의 파일을 읽고 수정할 수 있습니다.",
                    "Remote sessions can read and change files in this folder."
                ))
                .small()
                .weak(),
            );
        });
        card(ui, |ui| {
            permission(ui, &mut self.draft, &mut self.confirm_bypass);
        });
        card(ui, |ui| {
            if startup(ui, &mut autostart) {
                self.draft_autostart = Some(autostart);
            }
            ui.separator();
            language(ui, &mut self.draft);
        });
        ui.add_space(4.0);
        let ready = self.draft.relay_dir.is_some();
        if ui
            .add_enabled(ready, primary(tr!("저장하고 시작", "Save and start")))
            .clicked()
        {
            send(Cmd::Setup {
                config: self.draft.clone(),
                autostart,
            });
        }
        if !ready {
            ui.label(
                RichText::new(tr!(
                    "릴레이 폴더를 선택하면 시작할 수 있습니다.",
                    "Choose a relay folder to continue."
                ))
                .small()
                .weak(),
            );
        }
    }

    fn main(&mut self, ui: &mut Ui, s: &Snapshot) {
        card(ui, |ui| self.status(ui, s));
        if !s.pending.is_empty() {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                s.status == Status::Online,
                                Button::new(tr!("지금 재시작", "Restart now")),
                            )
                            .clicked()
                        {
                            self.ask(Cmd::Restart, s);
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center).with_main_wrap(true), |ui| {
                            ui.label(trf!(
                                "재시작하면 적용됩니다: {}",
                                "Applies after a restart: {}",
                                s.pending.join(", ")
                            ));
                        });
                    });
                });
            });
        }
        card(ui, |ui| {
            let mut cfg = s.config.clone();
            folder(ui, &mut cfg);
            ui.separator();
            permission(ui, &mut cfg, &mut self.confirm_bypass);
            ui.separator();
            toggle_row(
                ui,
                tr!("세션 미리 만들기", "Start a session in advance"),
                tr!(
                    "켜면 바로 접속할 수 있지만 메모리를 약 200MB 더 씁니다.",
                    "A session is ready as soon as you connect. Uses about 200 MB more memory."
                ),
                &mut cfg.precreate_session,
            );
            ui.separator();
            let mut on = s.autostart;
            if startup(ui, &mut on) {
                send(Cmd::SetAutostart(on));
            }
            ui.separator();
            language(ui, &mut cfg);
            if cfg != s.config {
                if let Some(state) = &mut self.state {
                    state.config = cfg.clone();
                }
                send(Cmd::SetConfig(cfg));
            }
        });
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Claude Code").strong());
                    ui.label(
                        RichText::new(s.version.as_deref().unwrap_or(tr!("버전 확인 중", "Checking version"))).weak(),
                    );
                    if let Some(days) = s.login_days {
                        let text = match days {
                            ..=0 => tr!("로그인이 오늘 만료됩니다", "Sign-in expires today").to_owned(),
                            d => trf!("로그인 {d}일 남음", "Sign-in expires in {d}d"),
                        };
                        let soon = days <= crate::auth::WARN_DAYS;
                        let text = RichText::new(text).small();
                        ui.label(if soon { text.color(ACCENT).strong() } else { text.weak() });
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let text = if s.updating {
                        tr!("업데이트하는 중", "Updating...")
                    } else {
                        tr!("업데이트", "Update")
                    };
                    if ui.add_enabled(!s.updating, Button::new(text)).clicked() {
                        send(Cmd::Update);
                    }
                    if s.status != Status::NeedsLogin && ui.button(tr!("다시 로그인", "Sign in again")).clicked() {
                        send(Cmd::Login);
                    }
                });
            });
            if !s.notice.is_empty() {
                ui.label(RichText::new(&s.notice).small());
            }
        });
        card(ui, |ui| {
            CollapsingHeader::new(tr!("최근 로그", "Recent log")).show(ui, |ui| {
                ScrollArea::vertical()
                    .max_height(160.0)
                    .stick_to_bottom(true)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for line in &s.log {
                            ui.add(Label::new(RichText::new(line).small()).wrap());
                        }
                    });
            });
        });
    }

    fn status(&mut self, ui: &mut Ui, s: &Snapshot) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(14.0, 28.0), Sense::hover());
            let [r, g, b] = s.status.color();
            ui.painter()
                .circle_filled(rect.center(), 6.0, Color32::from_rgb(r, g, b));
            ui.label(RichText::new(s.status.label()).size(20.0).strong());
            if let Some((n, max)) = s.sessions.filter(|_| s.status == Status::Online) {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(trf!("세션 {n} / {max}", "Sessions {n} / {max}")).weak());
                });
            }
        });
        if !s.detail.is_empty() {
            ui.add(Label::new(&s.detail).wrap());
        }
        ui.add_space(4.0);
        if self.confirm.is_some() {
            let n = s.sessions.map_or(0, |c| c.0);
            ui.label(trf!(
                "열려 있는 세션 {n}개의 연결이 끊어집니다.",
                "This disconnects open sessions: {n}."
            ));
            ui.horizontal(|ui| {
                if ui.add(primary(tr!("계속", "Continue"))).clicked()
                    && let Some(cmd) = self.confirm.take()
                {
                    send(cmd);
                }
                if ui.button(tr!("취소", "Cancel")).clicked() {
                    self.confirm = None;
                }
            });
            return;
        }
        ui.horizontal(|ui| {
            if s.status == Status::NeedsTrust
                && ui.add(primary(tr!("터미널에서 승인", "Approve in terminal"))).clicked()
            {
                send(Cmd::OpenTrust);
            }
            if s.status == Status::NeedsConsent
                && ui.add(primary(tr!("터미널에서 동의", "Approve in terminal"))).clicked()
            {
                send(Cmd::OpenConsent);
            }
            if s.status == Status::NeedsLogin
                && ui
                    .add(primary(tr!("브라우저로 로그인", "Sign in with browser")))
                    .clicked()
            {
                send(Cmd::Login);
            }
            if s.status.active() {
                if ui
                    .add_enabled(s.status != Status::Stopping, Button::new(tr!("중지", "Stop")))
                    .clicked()
                {
                    self.ask(Cmd::Stop, s);
                }
                if ui
                    .add_enabled(s.status == Status::Online, Button::new(tr!("재시작", "Restart")))
                    .clicked()
                {
                    self.ask(Cmd::Restart, s);
                }
            } else {
                let blocked = matches!(s.status, Status::NeedsTrust | Status::NeedsConsent | Status::NeedsLogin);
                let button = if blocked {
                    Button::new(tr!("다시 시도", "Try again"))
                } else {
                    primary(tr!("시작", "Start"))
                };
                if ui.add(button).clicked() {
                    send(if blocked { Cmd::Restart } else { Cmd::Start });
                }
            }
            if s.url.is_some() && ui.button(tr!("웹에서 열기", "Open in browser")).clicked() {
                send(Cmd::OpenWeb);
            }
        });
    }

    fn ask(&mut self, cmd: Cmd, s: &Snapshot) {
        if s.sessions.is_some_and(|c| c.0 > 0) {
            self.confirm = Some(cmd);
        } else {
            send(cmd);
        }
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                ToUi::State(s) => {
                    if self.state.as_ref().is_some_and(|old| old.status != s.status) {
                        self.confirm = None;
                    }
                    self.state = Some(*s);
                }
                ToUi::Confirm(cmd) => self.confirm = Some(cmd),
                ToUi::Focus => {}
            }
        }
        let bg = ui.visuals().panel_fill;
        CentralPanel::default()
            .frame(Frame::new().fill(bg).inner_margin(16))
            .show(ui, |ui| {
                let Some(state) = self.state.clone() else { return };
                let setup = state.config.relay_dir.is_none();
                if setup {
                    self.draft.language
                } else {
                    state.config.language
                }
                .apply();
                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    if setup {
                        self.setup(ui, &state)
                    } else {
                        self.main(ui, &state)
                    }
                });
            });
    }
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(10)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    ui.add_space(4.0);
}

fn primary(text: &str) -> Button<'_> {
    Button::new(RichText::new(text).color(Color32::WHITE)).fill(ACCENT)
}

fn folder(ui: &mut Ui, cfg: &mut Config) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let text = if cfg.relay_dir.is_some() {
                tr!("변경", "Change")
            } else {
                tr!("폴더 선택", "Choose folder")
            };
            if ui.button(text).clicked() {
                let mut dialog = rfd::FileDialog::new().set_title(tr!("릴레이 폴더 선택", "Choose relay folder"));
                if let Some(dir) = &cfg.relay_dir {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(dir) = dialog.pick_folder() {
                    cfg.relay_dir = Some(dir);
                }
            }
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.label(RichText::new(tr!("릴레이 폴더", "Relay folder")).strong());
                let path = cfg
                    .relay_dir
                    .as_ref()
                    .map_or(tr!("선택 안 됨", "Not selected").into(), |d| {
                        d.display().to_string()
                    });
                ui.add(Label::new(RichText::new(&path).weak()).truncate());
            });
        });
    });
}

fn startup(ui: &mut Ui, on: &mut bool) -> bool {
    toggle_row(
        ui,
        tr!("시작프로그램에 등록", "Run at startup"),
        tr!(
            "컴퓨터에 로그인하면 자동으로 실행되어 릴레이를 켭니다.",
            "Starts the app and the relay when you sign in to this computer."
        ),
        on,
    )
}

fn language(ui: &mut Ui, cfg: &mut Config) {
    ui.horizontal(|ui| {
        // 언어를 잘못 골라도 찾을 수 있게 두 언어로 표시한다.
        ui.label(RichText::new("언어 / Language").strong());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ComboBox::from_id_salt("language")
                .selected_text(cfg.language.label())
                .show_ui(ui, |ui| {
                    for l in Language::ALL {
                        ui.selectable_value(&mut cfg.language, l, l.label());
                    }
                });
        });
    });
}

fn permission(ui: &mut Ui, cfg: &mut Config, confirm: &mut bool) {
    ui.label(RichText::new(tr!("권한 모드", "Permission mode")).strong());
    let mut mode = cfg.permission_mode;
    ComboBox::from_id_salt("permission")
        .width(ui.available_width())
        .selected_text(mode.label())
        .show_ui(ui, |ui| {
            for m in PermissionMode::ALL {
                ui.selectable_value(&mut mode, m, m.label());
            }
        });
    if mode != cfg.permission_mode {
        *confirm = mode == PermissionMode::BypassPermissions;
        if !*confirm {
            cfg.permission_mode = mode;
        }
    }
    if *confirm {
        ui.add(
            Label::new(tr!(
                "원격 세션이 확인 없이 명령을 실행하고 파일을 지울 수 있습니다. 이 모드를 사용할까요?",
                "Remote sessions will be able to run commands and delete files without asking. Use this mode?"
            ))
            .wrap(),
        );
        ui.horizontal(|ui| {
            if ui.button(tr!("사용", "Use")).clicked() {
                cfg.permission_mode = PermissionMode::BypassPermissions;
                *confirm = false;
            }
            if ui.button(tr!("취소", "Cancel")).clicked() {
                *confirm = false;
            }
        });
    }
}

fn toggle_row(ui: &mut Ui, title: &str, help: &str, on: &mut bool) -> bool {
    let changed = ui
        .horizontal(|ui| {
            ui.label(RichText::new(title).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| toggle(ui, title, on))
                .inner
        })
        .inner;
    if !help.is_empty() {
        ui.add(Label::new(RichText::new(help).small().weak()).wrap());
    }
    changed
}

fn toggle(ui: &mut Ui, title: &str, on: &mut bool) -> bool {
    let (rect, mut response) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, title));
    let t = ui.ctx().animate_bool_responsive(response.id, *on);
    let off = ui.visuals().widgets.inactive.bg_fill;
    let p = ui.painter();
    p.rect_filled(rect, 11.0, off.lerp_to_gamma(ACCENT, t));
    let x = lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    p.circle_filled(pos2(x, rect.center().y), 8.0, Color32::WHITE);
    if response.has_focus() {
        p.rect_stroke(
            rect.expand(2.0),
            13.0,
            ui.visuals().selection.stroke,
            StrokeKind::Outside,
        );
    }
    response.changed()
}

#[cfg(windows)]
fn korean_fonts() -> Vec<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
    vec![dir.join("malgun.ttf")]
}

#[cfg(target_os = "macos")]
fn korean_fonts() -> Vec<PathBuf> {
    vec!["/System/Library/Fonts/AppleSDGothicNeo.ttc".into()]
}

#[cfg(target_os = "linux")]
fn korean_fonts() -> Vec<PathBuf> {
    let out = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", "sans-serif:lang=ko"])
        .output();
    out.ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(PathBuf::from)
        .into_iter()
        .collect()
}

fn style(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    for (i, path) in korean_fonts().into_iter().enumerate() {
        if let Ok(bytes) = std::fs::read(path) {
            let name = format!("system{i}");
            fonts
                .font_data
                .insert(name.clone(), Arc::new(FontData::from_owned(bytes)));
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts.families.entry(family).or_default().insert(i, name.clone());
            }
        }
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(ThemePreference::System);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 30.0;
        for (style, size) in [
            (TextStyle::Body, 14.0),
            (TextStyle::Button, 14.0),
            (TextStyle::Small, 12.0),
        ] {
            s.text_styles.insert(style, FontId::proportional(size));
        }
        let w = &mut s.visuals.widgets;
        for v in [
            &mut w.noninteractive,
            &mut w.inactive,
            &mut w.hovered,
            &mut w.active,
            &mut w.open,
        ] {
            v.corner_radius = CornerRadius::same(7);
        }
        s.visuals.selection.bg_fill = ACCENT;
    });
    ctx.style_mut_of(Theme::Dark, |s| {
        s.visuals.panel_fill = Color32::from_rgb(24, 25, 29);
        s.visuals.faint_bg_color = Color32::from_rgb(34, 35, 41);
        s.visuals.selection.stroke.color = Color32::WHITE;
    });
    ctx.style_mut_of(Theme::Light, |s| {
        s.visuals.panel_fill = Color32::from_rgb(244, 244, 246);
        s.visuals.faint_bg_color = Color32::WHITE;
        s.visuals.selection.stroke.color = Color32::WHITE;
    });
}
