//! Native 5-tab `wire` desktop Control Center rendered with `eframe` / `egui`.

use crate::state::{
    load_preferences, mcp_config_snippet, preferences_path, save_preferences, slugify_folder_name,
    GuiBridge, GuiCommand, GuiSnapshot, GuiTab,
};
use crate::theme::{
    accent_card_frame, apply_theme, card_frame, draw_brand_mark, draw_dot_matrix_card,
    primary_button, status_pill, ACCENT_INK, ACCENT_PEARL, ACCENT_PEARL_BORDER, ACCENT_PEARL_GLOW,
    ACCENT_WHITE, BG_CARD, BG_ELEVATED, BG_OBSIDIAN, BG_VOID, BORDER_SPECULAR, BORDER_SUBTLE,
    STATUS_AMBER, STATUS_EMERALD, STATUS_ROSE, TEXT_DIM, TEXT_MUTED, TEXT_PRIMARY,
};
use egui::{Align, Color32, CornerRadius, Layout, Margin, RichText, ScrollArea, Stroke, Vec2};
use std::time::{Duration, Instant};
use wire_core::{GuardMode, TunnelMode};

const KEY_TTLS: &[&str] = &["never", "10m", "1h", "24h", "7d", "30d"];

pub struct WireGuiApp {
    bridge: GuiBridge,
    active_tab: GuiTab,
    show_welcome: bool,
    dont_show_welcome: bool,
    new_key_label: String,
    new_key_scope: String,
    new_key_ttl: String,
    tunnel_mode_draft: TunnelMode,
    tunnel_domain_draft: String,
    tunnel_token_draft: String,
    tunnel_synced: bool,
    webhook_draft: String,
    local_toast: Option<(String, Instant)>,
    expanded_diff_id: Option<String>,
}

impl WireGuiApp {
    pub fn new(cc: &eframe::CreationContext<'_>, bridge: GuiBridge) -> Self {
        apply_theme(&cc.egui_ctx);
        let snap = bridge.snapshot();
        let prefs = load_preferences(&preferences_path());
        Self {
            bridge,
            active_tab: GuiTab::Home,
            show_welcome: prefs.show_welcome,
            dont_show_welcome: !prefs.show_welcome,
            new_key_label: "desktop-client".to_string(),
            new_key_scope: "*".to_string(),
            new_key_ttl: "never".to_string(),
            tunnel_mode_draft: snap.tunnel_mode,
            tunnel_domain_draft: snap.tunnel_domain.unwrap_or_default(),
            tunnel_token_draft: String::new(),
            tunnel_synced: false,
            webhook_draft: String::new(),
            local_toast: None,
            expanded_diff_id: None,
        }
    }

    fn persist_welcome_pref(&self) {
        let path = preferences_path();
        let mut prefs = load_preferences(&path);
        prefs.show_welcome = !self.dont_show_welcome;
        let _ = save_preferences(&path, &prefs);
    }

    fn copy(&mut self, ctx: &egui::Context, text: &str, label: &str) {
        ctx.copy_text(text.to_string());
        self.local_toast = Some((format!("Copied {label}"), Instant::now()));
    }

    fn open_dashboard(&mut self, admin_port: u16) {
        let url = format!("http://127.0.0.1:{admin_port}");
        if let Err(err) = open::that(&url) {
            self.local_toast = Some((format!("Could not open browser: {err}"), Instant::now()));
        }
    }

    fn pick_and_add_folder(&mut self) {
        if let Some(folder) = rfd::FileDialog::new()
            .set_title("Choose a folder to share with wire")
            .pick_folder()
        {
            let slug = slugify_folder_name(&folder);
            self.bridge.send(GuiCommand::AddRoute {
                slug,
                path: folder,
                read_only: false,
                strict_secrets: true,
                sandbox: true,
            });
            self.local_toast = Some(("Folder added to repo jails".to_string(), Instant::now()));
        }
    }

    fn draw_header(&mut self, ctx: &egui::Context, snap: &GuiSnapshot) {
        egui::TopBottomPanel::top("wire_header")
            .frame(
                egui::Frame::new()
                    .fill(BG_OBSIDIAN)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(18, 12)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    draw_brand_mark(ui, 28.0);
                    ui.add_space(6.0);
                    ui.label(RichText::new("wire").color(TEXT_PRIMARY).size(18.0).strong());
                    ui.label(
                        RichText::new(format!("v{}", snap.version))
                            .color(TEXT_MUTED)
                            .size(11.0)
                            .monospace(),
                    );
                    ui.add_space(10.0);
                    if snap.panic_locked {
                        status_pill(ui, "PANIC LOCKED", STATUS_ROSE);
                    } else if snap.running {
                        status_pill(ui, "ENGINE LIVE", STATUS_EMERALD);
                    } else {
                        status_pill(ui, "STANDBY", TEXT_MUTED);
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let cta_label = if snap.admin_port == 5555 {
                            "Open Web Dashboard (:5555) ->".to_string()
                        } else {
                            format!("Open Web Dashboard (:{}) ->", snap.admin_port)
                        };
                        if ui
                            .add(primary_button(&cta_label, Vec2::new(0.0, 32.0)))
                            .clicked()
                        {
                            self.open_dashboard(snap.admin_port);
                        }
                    });
                });
            });
    }

    fn draw_sidebar(&mut self, ctx: &egui::Context, snap: &GuiSnapshot) {
        egui::SidePanel::left("wire_nav")
            .resizable(false)
            .exact_width(206.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_OBSIDIAN)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(12, 14)),
            )
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("CONTROL CENTER")
                        .color(TEXT_DIM)
                        .size(10.0)
                        .strong(),
                );
                ui.add_space(8.0);

                let pending = snap.approvals.len();
                let tabs = [
                    (GuiTab::Home, "Home", None),
                    (
                        GuiTab::Folders,
                        "Folders",
                        (!snap.routes.is_empty()).then(|| snap.routes.len().to_string()),
                    ),
                    (
                        GuiTab::Keys,
                        "Keys",
                        Some(snap.keys.iter().filter(|k| k.active).count().to_string()),
                    ),
                    (GuiTab::Tunnel, "Tunnel & Mesh", None),
                    (GuiTab::Settings, "Settings", None),
                ];

                for (tab, label, badge) in tabs {
                    let selected = !self.show_welcome && self.active_tab == tab;
                    let fill = if selected {
                        ACCENT_PEARL_GLOW
                    } else {
                        Color32::TRANSPARENT
                    };
                    let stroke = if selected {
                        Stroke::new(1.0_f32, ACCENT_PEARL_BORDER)
                    } else {
                        Stroke::NONE
                    };
                    let text_color = if selected { TEXT_PRIMARY } else { TEXT_MUTED };

                    let resp = egui::Frame::new()
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(12, 9))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if selected {
                                    let (rect, _) = ui.allocate_exact_size(
                                        Vec2::new(3.0, 14.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(2),
                                        ACCENT_PEARL,
                                    );
                                }
                                ui.label(RichText::new(label).color(text_color).size(13.0).strong());
                                if let Some(b) = badge {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(b)
                                                .color(if selected {
                                                    ACCENT_PEARL
                                                } else {
                                                    TEXT_DIM
                                                })
                                                .size(11.0)
                                                .monospace(),
                                        );
                                    });
                                }
                            });
                        })
                        .response
                        .interact(egui::Sense::click());

                    if resp.clicked() {
                        self.show_welcome = false;
                        self.active_tab = tab;
                    }
                    ui.add_space(3.0);
                }

                ui.add_space(10.0);
                let guide_btn = egui::Button::new(
                    RichText::new("? How to Use")
                        .color(if self.show_welcome {
                            ACCENT_PEARL
                        } else {
                            TEXT_MUTED
                        })
                        .size(12.5)
                        .strong(),
                )
                .fill(if self.show_welcome {
                    ACCENT_PEARL_GLOW
                } else {
                    BG_CARD
                })
                .stroke(Stroke::new(
                    1.0_f32,
                    if self.show_welcome {
                        ACCENT_PEARL_BORDER
                    } else {
                        BORDER_SPECULAR
                    },
                ))
                .corner_radius(CornerRadius::same(10))
                .min_size(Vec2::new(ui.available_width(), 34.0));
                if ui.add(guide_btn).clicked() {
                    self.show_welcome = true;
                }

                if pending > 0 {
                    ui.add_space(10.0);
                    status_pill(
                        ui,
                        &format!("{pending} APPROVAL PENDING"),
                        STATUS_AMBER,
                    );
                }

                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    egui::Frame::new()
                        .fill(BG_VOID)
                        .stroke(Stroke::new(1.0_f32, BORDER_SPECULAR))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::same(11))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let state_color = if snap.running {
                                STATUS_EMERALD
                            } else {
                                TEXT_DIM
                            };
                            ui.horizontal(|ui| {
                                let (dot, _) =
                                    ui.allocate_exact_size(Vec2::splat(7.0), egui::Sense::hover());
                                ui.painter().circle_filled(dot.center(), 3.2, state_color);
                                ui.label(
                                    RichText::new(format!("MCP :{}", snap.mcp_port))
                                        .color(TEXT_PRIMARY)
                                        .size(11.5)
                                        .monospace()
                                        .strong(),
                                );
                            });
                            ui.label(
                                RichText::new(format!(
                                    "RAM {:.1} MB · CPU {:.0}%",
                                    snap.proc_ram_mb, snap.cpu_pct
                                ))
                                .color(TEXT_MUTED)
                                .size(11.0)
                                .monospace(),
                            );
                            ui.label(
                                RichText::new(format!("Tunnel: {}", snap.tunnel_mode.as_str()))
                                    .color(TEXT_DIM)
                                    .size(10.5),
                            );
                        });
                });
            });
    }

    fn draw_welcome(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, snap: &GuiSnapshot) {
        let base_url = snap
            .tunnel_url
            .clone()
            .unwrap_or_else(|| format!("http://{}:{}", snap.bind, snap.mcp_port));
        let endpoint = format!("{}/mcp", base_url.trim_end_matches('/'));
        let snippet = mcp_config_snippet(&endpoint, snap.newly_created_key.as_deref());

        accent_card_frame(BG_CARD, ACCENT_PEARL_BORDER).show(ui, |ui| {
            ui.horizontal(|ui| {
                draw_brand_mark(ui, 44.0);
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    status_pill(ui, "WELCOME GUIDE", ACCENT_PEARL);
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Welcome to wire")
                            .color(TEXT_PRIMARY)
                            .size(24.0)
                            .strong(),
                    );
                    ui.label(
                        RichText::new(
                            "Connect AI tools directly to your local projects with strict repo jails, undo history, and kernel sandboxing.",
                        )
                        .color(TEXT_MUTED)
                        .size(13.0),
                    );
                });
            });
        });

        ui.add_space(14.0);

        ui.columns(3, |cols| {
            // Step 1: Pick a project folder
            card_frame().show(&mut cols[0], |ui| {
                ui.set_min_height(190.0);
                ui.label(
                    RichText::new("01 · PICK FOLDER")
                        .color(ACCENT_PEARL)
                        .size(10.5)
                        .strong(),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Choose a Project")
                        .color(TEXT_PRIMARY)
                        .size(16.0)
                        .strong(),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "AI tools stay locked inside folders you explicitly allow. Nothing else on your machine is exposed.",
                    )
                    .color(TEXT_MUTED)
                    .size(12.0),
                );
                ui.add_space(14.0);
                if ui
                    .add(primary_button("Add Folder", Vec2::new(124.0, 32.0)))
                    .clicked()
                {
                    self.pick_and_add_folder();
                }
                if !snap.routes.is_empty() {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("{} folder(s) ready", snap.routes.len()))
                            .color(STATUS_EMERALD)
                            .size(11.0)
                            .monospace(),
                    );
                }
            });

            // Step 2: Copy AI config
            card_frame().show(&mut cols[1], |ui| {
                ui.set_min_height(190.0);
                ui.label(
                    RichText::new("02 · CONNECT AI")
                        .color(ACCENT_PEARL)
                        .size(10.5)
                        .strong(),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Copy MCP Config")
                        .color(TEXT_PRIMARY)
                        .size(16.0)
                        .strong(),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Paste this JSON snippet into Gemini CLI, Claude Desktop, or Cursor MCP settings to connect.",
                    )
                    .color(TEXT_MUTED)
                    .size(12.0),
                );
                ui.add_space(14.0);
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Copy JSON Config")
                                .color(TEXT_PRIMARY)
                                .size(12.5)
                                .strong(),
                        )
                        .fill(BG_ELEVATED)
                        .stroke(Stroke::new(1.0_f32, BORDER_SPECULAR))
                        .corner_radius(CornerRadius::same(99))
                        .min_size(Vec2::new(140.0, 32.0)),
                    )
                    .clicked()
                {
                    self.copy(ctx, &snippet, "MCP JSON config");
                }
            });

            // Step 3: Full dashboard
            card_frame().show(&mut cols[2], |ui| {
                ui.set_min_height(190.0);
                ui.label(
                    RichText::new("03 · CONTROL")
                        .color(ACCENT_PEARL)
                        .size(10.5)
                        .strong(),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Launch Dashboard")
                        .color(TEXT_PRIMARY)
                        .size(16.0)
                        .strong(),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Inspect live tool calls, approve guarded writes, browse diffs, and monitor latency on port 5555.",
                    )
                    .color(TEXT_MUTED)
                    .size(12.0),
                );
                ui.add_space(14.0);
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(format!("Open :{}", snap.admin_port))
                                .color(TEXT_PRIMARY)
                                .size(12.5)
                                .strong(),
                        )
                        .fill(BG_ELEVATED)
                        .stroke(Stroke::new(1.0_f32, BORDER_SPECULAR))
                        .corner_radius(CornerRadius::same(99))
                        .min_size(Vec2::new(124.0, 32.0)),
                    )
                    .clicked()
                {
                    self.open_dashboard(snap.admin_port);
                }
            });
        });

        ui.add_space(14.0);

        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut self.dont_show_welcome, "Don't show on startup")
                    .changed()
                {
                    self.persist_welcome_pref();
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(primary_button(
                            "Enter Control Center ->",
                            Vec2::new(190.0, 38.0),
                        ))
                        .clicked()
                    {
                        self.persist_welcome_pref();
                        self.show_welcome = false;
                    }
                });
            });
        });
    }

    fn draw_approval_banner(&mut self, ui: &mut egui::Ui, snap: &GuiSnapshot) {
        for item in &snap.approvals {
            let bg = Color32::from_rgba_unmultiplied(0xF5, 0xD0, 0xA9, 20);
            accent_card_frame(bg, STATUS_AMBER).show(ui, |ui| {
                ui.horizontal(|ui| {
                    status_pill(ui, "GUARDED ACTION", STATUS_AMBER);
                    ui.label(
                        RichText::new(format!("{} on {}", item.tool, item.route))
                            .color(TEXT_PRIMARY)
                            .strong(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let deny = egui::Button::new(
                            RichText::new("Deny").color(ACCENT_INK).strong(),
                        )
                        .fill(STATUS_ROSE)
                        .corner_radius(CornerRadius::same(99));
                        let approve = egui::Button::new(
                            RichText::new("Approve").color(ACCENT_INK).strong(),
                        )
                        .fill(STATUS_EMERALD)
                        .corner_radius(CornerRadius::same(99));
                        if ui.add(deny).clicked() {
                            self.bridge.send(GuiCommand::ResolveApproval {
                                id: item.id.clone(),
                                approved: false,
                            });
                        }
                        if ui.add(approve).clicked() {
                            self.bridge.send(GuiCommand::ResolveApproval {
                                id: item.id.clone(),
                                approved: true,
                            });
                        }
                    });
                });
                ui.label(
                    RichText::new(format!("{} — {}", item.path, item.summary))
                        .color(TEXT_MUTED)
                        .size(12.0),
                );
                if !item.diff.is_empty() {
                    let expanded = self.expanded_diff_id.as_deref() == Some(item.id.as_str());
                    if ui
                        .small_button(if expanded {
                            "Hide preview"
                        } else {
                            "Show preview"
                        })
                        .clicked()
                    {
                        self.expanded_diff_id = if expanded {
                            None
                        } else {
                            Some(item.id.clone())
                        };
                    }
                    if expanded {
                        egui::Frame::new()
                            .fill(BG_VOID)
                            .stroke(Stroke::new(1.0_f32, BORDER_SPECULAR))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(&item.diff)
                                        .color(TEXT_PRIMARY)
                                        .size(11.0)
                                        .monospace(),
                                );
                            });
                    }
                }
            });
            ui.add_space(10.0);
        }
    }

    fn draw_toast(&mut self, ui: &mut egui::Ui, snap: &GuiSnapshot) {
        if let Some((msg, is_err)) = &snap.status_banner {
            let color = if *is_err {
                STATUS_ROSE
            } else {
                STATUS_EMERALD
            };
            let bg = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 20);
            accent_card_frame(bg, color).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(msg).color(TEXT_PRIMARY).size(12.5));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Dismiss").clicked() {
                            self.bridge.send(GuiCommand::ClearBanner);
                        }
                    });
                });
            });
            ui.add_space(8.0);
        }
        if let Some((msg, at)) = &self.local_toast {
            if at.elapsed() < Duration::from_secs(3) {
                accent_card_frame(ACCENT_PEARL_GLOW, ACCENT_PEARL_BORDER).show(ui, |ui| {
                    ui.label(RichText::new(msg).color(TEXT_PRIMARY).size(12.0));
                });
                ui.add_space(8.0);
            } else {
                self.local_toast = None;
            }
        }
    }

    fn draw_home(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, snap: &GuiSnapshot) {
        // Nothing OS 5×7 Dot-Matrix Telemetry Row
        ui.columns(3, |cols| {
            let lat_val = format!("{:.1}", snap.avg_latency_ms.min(999.9));
            let lat_ratio = (1.0 - (snap.avg_latency_ms as f32 / 120.0)).clamp(0.08, 1.0);
            draw_dot_matrix_card(&mut cols[0], "AVG LATENCY", &lat_val, "MS", lat_ratio, true);

            let req_val = if snap.total_requests >= 1000 {
                format!("{:.1}K", snap.total_requests as f64 / 1000.0)
            } else {
                snap.total_requests.to_string()
            };
            let req_ratio = ((snap.total_requests as f32) / 500.0).clamp(0.06, 1.0);
            draw_dot_matrix_card(&mut cols[1], "MCP CALLS", &req_val, "REQ", req_ratio, false);

            let cpu_val = format!("{:.0}%", snap.cpu_pct.clamp(0.0, 100.0));
            let cpu_ratio = (snap.cpu_pct / 100.0).clamp(0.05, 1.0);
            draw_dot_matrix_card(&mut cols[2], "CPU LOAD", &cpu_val, "CORE", cpu_ratio, false);
        });

        ui.add_space(12.0);

        // Hero Engine Card
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    let status_text = if snap.running {
                        format!("RUNNING · {}:{}", snap.bind, snap.mcp_port)
                    } else {
                        "STANDBY".to_string()
                    };
                    let color = if snap.running {
                        STATUS_EMERALD
                    } else {
                        TEXT_MUTED
                    };
                    ui.label(
                        RichText::new("ENGINE STATUS")
                            .color(TEXT_DIM)
                            .size(10.5)
                            .strong(),
                    );
                    ui.add_space(2.0);
                    ui.label(RichText::new(status_text).color(color).size(21.0).strong());
                    ui.label(
                        RichText::new(if snap.running {
                            format!(
                                "Uptime {}s · RAM {:.1} MB · {} folder(s) · {} active key(s)",
                                snap.uptime_secs,
                                snap.proc_ram_mb,
                                snap.routes.len(),
                                snap.keys.iter().filter(|k| k.active).count()
                            )
                        } else {
                            "Start the engine to bring MCP and the local dashboard online."
                                .to_string()
                        })
                        .color(TEXT_MUTED)
                        .size(12.5),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if snap.running {
                        let stop = egui::Button::new(
                            RichText::new("Stop Engine")
                                .color(TEXT_PRIMARY)
                                .size(13.0)
                                .strong(),
                        )
                        .fill(BG_ELEVATED)
                        .stroke(Stroke::new(1.0_f32, BORDER_SPECULAR))
                        .corner_radius(CornerRadius::same(99))
                        .min_size(Vec2::new(132.0, 38.0));
                        if ui.add(stop).clicked() {
                            self.bridge.send(GuiCommand::StopEngine);
                        }
                    } else if ui
                        .add(primary_button("Start Engine", Vec2::new(132.0, 38.0)))
                        .clicked()
                    {
                        self.bridge.send(GuiCommand::StartEngine);
                    }
                });
            });
        });

        ui.add_space(12.0);

        // Safety Switch Row
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("SAFETY CONTROLS")
                            .color(TEXT_DIM)
                            .size(10.5)
                            .strong(),
                    );
                    ui.label(
                        RichText::new(match snap.guard_mode {
                            GuardMode::Guarded => {
                                "Guarded mode: AI writes and shell commands wait for approval."
                            }
                            GuardMode::Turbo => {
                                "Turbo mode: AI edits execute immediately with Undo snapshots."
                            }
                        })
                        .color(TEXT_MUTED)
                        .size(12.0),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let panic_label = if snap.panic_locked {
                        "UNLOCK ENGINE"
                    } else {
                        "PANIC KILL-SWITCH"
                    };
                    let panic_fill = if snap.panic_locked {
                        STATUS_AMBER
                    } else {
                        STATUS_ROSE
                    };
                    let panic_btn = egui::Button::new(
                        RichText::new(panic_label)
                            .color(ACCENT_INK)
                            .size(12.0)
                            .strong(),
                    )
                    .fill(panic_fill)
                    .corner_radius(CornerRadius::same(99))
                    .min_size(Vec2::new(158.0, 36.0));
                    if ui.add(panic_btn).clicked() {
                        self.bridge
                            .send(GuiCommand::SetPanic(!snap.panic_locked));
                    }

                    ui.add_space(8.0);
                    let guarded = snap.guard_mode == GuardMode::Guarded;
                    let g_btn = egui::Button::new(
                        RichText::new("Guarded")
                            .color(if guarded { ACCENT_INK } else { TEXT_MUTED })
                            .strong(),
                    )
                    .fill(if guarded { STATUS_AMBER } else { BG_ELEVATED })
                    .corner_radius(CornerRadius::same(99))
                    .min_size(Vec2::new(82.0, 34.0));
                    let t_btn = egui::Button::new(
                        RichText::new("Turbo")
                            .color(if !guarded { ACCENT_INK } else { TEXT_MUTED })
                            .strong(),
                    )
                    .fill(if !guarded { ACCENT_WHITE } else { BG_ELEVATED })
                    .corner_radius(CornerRadius::same(99))
                    .min_size(Vec2::new(72.0, 34.0));

                    if ui.add(g_btn).clicked() {
                        self.bridge
                            .send(GuiCommand::SetGuardMode(GuardMode::Guarded));
                    }
                    if ui.add(t_btn).clicked() {
                        self.bridge
                            .send(GuiCommand::SetGuardMode(GuardMode::Turbo));
                    }
                });
            });
        });

        ui.add_space(12.0);

        // Quick Setup Card
        let base_url = snap
            .tunnel_url
            .clone()
            .unwrap_or_else(|| format!("http://{}:{}", snap.bind, snap.mcp_port));
        let endpoint = format!("{}/mcp", base_url.trim_end_matches('/'));
        let snippet = mcp_config_snippet(&endpoint, snap.newly_created_key.as_deref());

        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("QUICK SETUP")
                            .color(TEXT_DIM)
                            .size(10.5)
                            .strong(),
                    );
                    ui.label(
                        RichText::new(
                            "Paste into Gemini CLI, Claude Desktop, or Cursor MCP settings.",
                        )
                        .color(TEXT_MUTED)
                        .size(12.0),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Copy JSON Config").clicked() {
                        self.copy(ctx, &snippet, "MCP JSON config");
                    }
                    if ui.button("Copy Endpoint URL").clicked() {
                        self.copy(ctx, &endpoint, "MCP endpoint URL");
                    }
                });
            });
            ui.add_space(8.0);
            egui::Frame::new()
                .fill(BG_VOID)
                .stroke(Stroke::new(1.0_f32, BORDER_SPECULAR))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(&snippet)
                            .color(TEXT_PRIMARY)
                            .size(12.0)
                            .monospace(),
                    );
                });
            if let Some(key) = &snap.newly_created_key {
                ui.add_space(8.0);
                accent_card_frame(ACCENT_PEARL_GLOW, ACCENT_PEARL_BORDER).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("First-run key generated (shown once):")
                                .color(ACCENT_PEARL)
                                .size(12.0)
                                .strong(),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Hide").clicked() {
                                self.bridge.send(GuiCommand::ClearCreatedKey);
                            }
                            if ui.small_button("Copy Key").clicked() {
                                self.copy(ctx, key, "API key");
                            }
                        });
                    });
                    ui.label(
                        RichText::new(key)
                            .color(TEXT_PRIMARY)
                            .size(12.0)
                            .monospace(),
                    );
                });
            }
        });
    }

    fn draw_folders(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, snap: &GuiSnapshot) {
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("REPO JAILS")
                            .color(TEXT_DIM)
                            .size(10.5)
                            .strong(),
                    );
                    ui.label(
                        RichText::new(
                            "Hard-jail AI tools to specific folders with independent safety toggles.",
                        )
                        .color(TEXT_MUTED)
                        .size(12.5),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(primary_button("+ Add Folder", Vec2::new(124.0, 34.0)))
                        .clicked()
                    {
                        self.pick_and_add_folder();
                    }
                });
            });
        });

        ui.add_space(10.0);

        if snap.routes.is_empty() {
            card_frame().show(ui, |ui| {
                ui.label(
                    RichText::new(
                        "No folders registered yet. Click '+ Add Folder' to pick a project directory.",
                    )
                    .color(TEXT_MUTED)
                    .size(13.0),
                );
            });
            return;
        }

        for r in &snap.routes {
            card_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!("/mcp/d/{}", r.slug))
                                .color(ACCENT_PEARL)
                                .size(14.5)
                                .monospace()
                                .strong(),
                        );
                        ui.label(
                            RichText::new(r.path.display().to_string())
                                .color(TEXT_MUTED)
                                .size(12.0)
                                .monospace(),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Remove").color(STATUS_ROSE))
                                    .fill(BG_ELEVATED)
                                    .corner_radius(CornerRadius::same(99)),
                            )
                            .clicked()
                        {
                            self.bridge.send(GuiCommand::RemoveRoute {
                                slug: r.slug.clone(),
                            });
                        }
                        let url =
                            format!("http://{}:{}/mcp/d/{}", snap.bind, snap.mcp_port, r.slug);
                        if ui.button("Copy URL").clicked() {
                            self.copy(ctx, &url, &format!("{} URL", r.slug));
                        }
                    });
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let mut ro = r.read_only;
                    let mut strict = r.strict_secrets;
                    let mut sb = r.sandbox;
                    let c1 = ui.checkbox(&mut ro, "Read-Only").changed();
                    let c2 = ui.checkbox(&mut strict, "Strict Secret Redact").changed();
                    let c3 = ui.checkbox(&mut sb, "Kernel Sandbox").changed();
                    if c1 || c2 || c3 {
                        self.bridge.send(GuiCommand::UpdateRoute {
                            slug: r.slug.clone(),
                            read_only: ro,
                            strict_secrets: strict,
                            sandbox: sb,
                        });
                    }
                });
            });
            ui.add_space(8.0);
        }
    }

    fn draw_keys(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, snap: &GuiSnapshot) {
        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new("CREATE API KEY")
                    .color(TEXT_DIM)
                    .size(10.5)
                    .strong(),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Label").color(TEXT_MUTED).size(12.0));
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_key_label)
                        .desired_width(170.0)
                        .hint_text("e.g. cursor-desktop"),
                );

                ui.label(RichText::new("Scope").color(TEXT_MUTED).size(12.0));
                egui::ComboBox::from_id_salt("key_scope_select")
                    .selected_text(&self.new_key_scope)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.new_key_scope,
                            "*".to_string(),
                            "* (all folders)",
                        );
                        for r in &snap.routes {
                            let scope = format!("d/{}", r.slug);
                            ui.selectable_value(&mut self.new_key_scope, scope.clone(), scope);
                        }
                    });

                ui.label(RichText::new("TTL").color(TEXT_MUTED).size(12.0));
                egui::ComboBox::from_id_salt("key_ttl_select")
                    .selected_text(&self.new_key_ttl)
                    .show_ui(ui, |ui| {
                        for ttl in KEY_TTLS {
                            ui.selectable_value(&mut self.new_key_ttl, (*ttl).to_string(), *ttl);
                        }
                    });

                if ui
                    .add(primary_button("+ Create API Key", Vec2::new(134.0, 32.0)))
                    .clicked()
                    && !self.new_key_label.trim().is_empty()
                {
                    self.bridge.send(GuiCommand::CreateKey {
                        label: self.new_key_label.trim().to_string(),
                        scope: self.new_key_scope.clone(),
                        ttl: self.new_key_ttl.clone(),
                    });
                }
            });
        });

        if let Some(created) = &snap.newly_created_key {
            ui.add_space(10.0);
            let bg = Color32::from_rgba_unmultiplied(0x34, 0xD3, 0x99, 20);
            accent_card_frame(bg, STATUS_EMERALD).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Save this key now — it is shown only once:")
                            .color(STATUS_EMERALD)
                            .strong(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Dismiss").clicked() {
                            self.bridge.send(GuiCommand::ClearCreatedKey);
                        }
                        if ui.small_button("Copy Key").clicked() {
                            self.copy(ctx, created, "API key");
                        }
                    });
                });
                ui.label(
                    RichText::new(created)
                        .color(TEXT_PRIMARY)
                        .size(13.0)
                        .monospace(),
                );
            });
        }

        ui.add_space(10.0);

        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new("VAULT KEYS")
                    .color(TEXT_DIM)
                    .size(10.5)
                    .strong(),
            );
            ui.add_space(6.0);
            if snap.keys.is_empty() {
                ui.label(RichText::new("No API keys stored yet.").color(TEXT_MUTED));
                return;
            }
            for k in &snap.keys {
                ui.horizontal(|ui| {
                    let (status_txt, status_col) = if k.revoked {
                        ("REVOKED", STATUS_ROSE)
                    } else if k.expired {
                        ("EXPIRED", STATUS_AMBER)
                    } else {
                        ("ACTIVE", STATUS_EMERALD)
                    };
                    status_pill(ui, status_txt, status_col);
                    ui.label(RichText::new(&k.label).color(TEXT_PRIMARY).strong());
                    ui.label(
                        RichText::new(format!("{}...", k.key_prefix))
                            .color(TEXT_MUTED)
                            .monospace(),
                    );
                    ui.label(
                        RichText::new(format!("scope={}", k.scope))
                            .color(TEXT_DIM)
                            .size(12.0)
                            .monospace(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if k.active
                            && ui
                                .add(
                                    egui::Button::new(RichText::new("Revoke").color(STATUS_ROSE))
                                        .fill(BG_ELEVATED)
                                        .corner_radius(CornerRadius::same(99)),
                                )
                                .clicked()
                        {
                            self.bridge.send(GuiCommand::RevokeKey { id: k.id.clone() });
                        }
                    });
                });
                ui.separator();
            }
        });
    }

    fn draw_tunnel(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, snap: &GuiSnapshot) {
        if !self.tunnel_synced {
            self.tunnel_mode_draft = snap.tunnel_mode;
            self.tunnel_domain_draft = snap.tunnel_domain.clone().unwrap_or_default();
            self.tunnel_synced = true;
        }

        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("REMOTE TUNNEL")
                        .color(TEXT_DIM)
                        .size(10.5)
                        .strong(),
                );
                let badge_col = match snap.tunnel_state.as_str() {
                    "online" => STATUS_EMERALD,
                    "starting" | "restarting" => STATUS_AMBER,
                    "error" | "missing_binary" => STATUS_ROSE,
                    _ => TEXT_MUTED,
                };
                status_pill(ui, &snap.tunnel_state.to_uppercase(), badge_col);
            });
            ui.add_space(10.0);

            ui.horizontal_wrapped(|ui| {
                let modes = [
                    (TunnelMode::Local, "Local Only"),
                    (TunnelMode::CloudflareQuick, "Cloudflare Quick"),
                    (TunnelMode::CloudflareNamed, "Cloudflare Named"),
                    (TunnelMode::Ngrok, "ngrok"),
                ];
                for (mode, label) in modes {
                    let selected = self.tunnel_mode_draft == mode;
                    let btn = egui::Button::new(
                        RichText::new(label)
                            .color(if selected { ACCENT_INK } else { TEXT_MUTED })
                            .strong(),
                    )
                    .fill(if selected { ACCENT_WHITE } else { BG_ELEVATED })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if selected {
                            ACCENT_WHITE
                        } else {
                            BORDER_SPECULAR
                        },
                    ))
                    .corner_radius(CornerRadius::same(99))
                    .min_size(Vec2::new(136.0, 34.0));
                    if ui.add(btn).clicked() {
                        self.tunnel_mode_draft = mode;
                    }
                }
            });

            if matches!(
                self.tunnel_mode_draft,
                TunnelMode::CloudflareNamed | TunnelMode::Ngrok
            ) {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Token (encrypted)").color(TEXT_MUTED).size(12.0));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tunnel_token_draft)
                            .password(true)
                            .desired_width(260.0)
                            .hint_text("Leave blank to keep saved token"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Domain (optional)").color(TEXT_MUTED).size(12.0));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tunnel_domain_draft)
                            .desired_width(260.0)
                            .hint_text("e.g. wire.yourdomain.com"),
                    );
                });
            }

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui
                    .add(primary_button(
                        "Save & Apply Tunnel",
                        Vec2::new(164.0, 34.0),
                    ))
                    .clicked()
                {
                    let tok = (!self.tunnel_token_draft.trim().is_empty())
                        .then(|| self.tunnel_token_draft.trim().to_string());
                    let dom = (!self.tunnel_domain_draft.trim().is_empty())
                        .then(|| self.tunnel_domain_draft.trim().to_string());
                    self.bridge.send(GuiCommand::SetTunnel {
                        mode: self.tunnel_mode_draft,
                        token: tok,
                        domain: dom,
                    });
                    self.tunnel_token_draft.clear();
                }

                if let Some(url) = &snap.tunnel_url {
                    ui.add_space(8.0);
                    ui.label(RichText::new(url).color(STATUS_EMERALD).monospace());
                    if ui.button("Copy URL").clicked() {
                        self.copy(ctx, url, "public HTTPS URL");
                    }
                }
            });

            if let Some(err) = &snap.tunnel_error {
                ui.add_space(6.0);
                ui.label(RichText::new(err).color(STATUS_ROSE).size(12.0));
            }
        });

        ui.add_space(12.0);

        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("FLEET MESH NODES")
                        .color(TEXT_DIM)
                        .size(10.5)
                        .strong(),
                );
                ui.label(
                    RichText::new(format!("local: @{}", snap.fleet_local_node))
                        .color(TEXT_MUTED)
                        .size(11.5)
                        .monospace(),
                );
            });
            ui.add_space(6.0);
            if snap.fleet_nodes.is_empty() {
                ui.label(
                    RichText::new(
                        "No remote devices joined yet. Run `wire join` on another machine to link it over QUIC.",
                    )
                    .color(TEXT_MUTED)
                    .size(12.5),
                );
                return;
            }
            for n in &snap.fleet_nodes {
                ui.horizontal(|ui| {
                    status_pill(
                        ui,
                        if n.online { "ONLINE" } else { "OFFLINE" },
                        if n.online { STATUS_EMERALD } else { TEXT_DIM },
                    );
                    ui.label(
                        RichText::new(format!("@{}", n.name))
                            .color(TEXT_PRIMARY)
                            .strong(),
                    );
                    ui.label(RichText::new(&n.addr).color(TEXT_MUTED).monospace());
                    ui.label(
                        RichText::new(format!(
                            "{} · {} · {:.1}ms · CPU {:.0}% · RAM {:.0}%",
                            n.transport, n.os, n.ping_ms, n.cpu_percent, n.ram_percent
                        ))
                        .color(TEXT_DIM)
                        .size(11.5),
                    );
                });
                ui.separator();
            }
        });
    }

    fn draw_settings(&mut self, ui: &mut egui::Ui, snap: &GuiSnapshot) {
        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new("DESKTOP PREFERENCES")
                    .color(TEXT_DIM)
                    .size(10.5)
                    .strong(),
            );
            ui.add_space(6.0);
            let mut auto = snap.auto_start_engine;
            if ui
                .checkbox(&mut auto, "Auto-Start Engine when opening wire desktop app")
                .changed()
            {
                self.bridge.send(GuiCommand::SetAutoStart(auto));
            }
            if ui
                .checkbox(&mut self.dont_show_welcome, "Skip Welcome Guide on startup")
                .changed()
            {
                self.persist_welcome_pref();
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .button("Install Background Service (Auto-Start on Login)")
                    .clicked()
                {
                    self.bridge.send(GuiCommand::InstallService);
                }
                if ui.button("Open Welcome Guide").clicked() {
                    self.show_welcome = true;
                }
            });
        });

        ui.add_space(10.0);

        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new("MOBILE PUSH WEBHOOK")
                    .color(TEXT_DIM)
                    .size(10.5)
                    .strong(),
            );
            ui.label(
                RichText::new(
                    "Get alerted on ntfy.sh, Discord, or Slack when an AI requests approval.",
                )
                .color(TEXT_MUTED)
                .size(12.0),
            );
            if let Some(masked) = &snap.webhook_masked {
                ui.label(
                    RichText::new(format!("Saved: {masked}"))
                        .color(STATUS_EMERALD)
                        .size(12.0)
                        .monospace(),
                );
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.webhook_draft)
                        .desired_width(340.0)
                        .hint_text("https://ntfy.sh/your-topic"),
                );
                if ui.button("Save Webhook").clicked() && !self.webhook_draft.trim().is_empty() {
                    self.bridge.send(GuiCommand::SetWebhook {
                        url: self.webhook_draft.trim().to_string(),
                    });
                    self.webhook_draft.clear();
                }
                if ui.button("Send Test Alert").clicked() {
                    self.bridge.send(GuiCommand::TestWebhook);
                }
            });
        });

        ui.add_space(10.0);

        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("SYSTEM DIAGNOSTICS (WIRE DOCTOR)")
                        .color(TEXT_DIM)
                        .size(10.5)
                        .strong(),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let lbl = if snap.doctor_running {
                        "Running..."
                    } else {
                        "Run Diagnostics"
                    };
                    if ui
                        .add_enabled(
                            !snap.doctor_running,
                            primary_button(lbl, Vec2::new(138.0, 32.0)),
                        )
                        .clicked()
                    {
                        self.bridge.send(GuiCommand::RunDoctor);
                    }
                });
            });
            ui.add_space(8.0);
            if snap.doctor_rows.is_empty() {
                ui.label(
                    RichText::new(
                        "Click 'Run Diagnostics' to check config, vault key, ports, sandbox, and warm shell latency.",
                    )
                    .color(TEXT_MUTED)
                    .size(12.5),
                );
                return;
            }
            egui::Grid::new("doctor_grid")
                .num_columns(3)
                .spacing([14.0, 6.0])
                .show(ui, |ui| {
                    for row in &snap.doctor_rows {
                        let col = if row.status == "PASS" {
                            STATUS_EMERALD
                        } else {
                            STATUS_AMBER
                        };
                        ui.label(RichText::new(&row.name).color(TEXT_PRIMARY).monospace());
                        status_pill(ui, &row.status, col);
                        ui.label(RichText::new(&row.detail).color(TEXT_MUTED).size(12.0));
                        ui.end_row();
                    }
                });
        });
    }
}

impl eframe::App for WireGuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let snap = self.bridge.snapshot();
        self.draw_header(ctx, &snap);
        self.draw_sidebar(ctx, &snap);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG_VOID)
                    .inner_margin(Margin::same(18)),
            )
            .show(ctx, |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    self.draw_approval_banner(ui, &snap);
                    self.draw_toast(ui, &snap);
                    if self.show_welcome {
                        self.draw_welcome(ctx, ui, &snap);
                    } else {
                        match self.active_tab {
                            GuiTab::Home => self.draw_home(ctx, ui, &snap),
                            GuiTab::Folders => self.draw_folders(ctx, ui, &snap),
                            GuiTab::Keys => self.draw_keys(ctx, ui, &snap),
                            GuiTab::Tunnel => self.draw_tunnel(ctx, ui, &snap),
                            GuiTab::Settings => self.draw_settings(ui, &snap),
                        }
                    }
                });
            });

        ctx.request_repaint_after(Duration::from_millis(450));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.bridge.send(GuiCommand::Shutdown);
    }
}
