//! Native 5-tab `wire` desktop Control Center rendered with `eframe` / `egui`.

use crate::state::{
    mcp_config_snippet, slugify_folder_name, GuiBridge, GuiCommand, GuiSnapshot, GuiTab,
};
use crate::theme::{
    accent_card_frame, apply_theme, card_frame, status_pill, ACCENT_ORANGE, ACCENT_ORANGE_HOVER,
    BG_CARD, BG_ELEVATED, BG_VOID, BORDER_SUBTLE, STATUS_AMBER, STATUS_CRIMSON, STATUS_EMERALD,
    TEXT_BONE, TEXT_DIM, TEXT_MUTED,
};
use egui::{Align, Color32, CornerRadius, Layout, Margin, RichText, ScrollArea, Stroke, Vec2};
use std::time::{Duration, Instant};
use wire_core::{GuardMode, TunnelMode};

const KEY_TTLS: &[&str] = &["never", "10m", "1h", "24h", "7d", "30d"];

pub struct WireGuiApp {
    bridge: GuiBridge,
    active_tab: GuiTab,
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
        Self {
            bridge,
            active_tab: GuiTab::Home,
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

    fn draw_header(&mut self, ctx: &egui::Context, snap: &GuiSnapshot) {
        egui::TopBottomPanel::top("wire_header")
            .frame(
                egui::Frame::new()
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(18, 11)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    // Geometric brand mark
                    egui::Frame::new()
                        .fill(BG_ELEVATED)
                        .stroke(Stroke::new(1.0, ACCENT_ORANGE))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(9, 4))
                        .show(ui, |ui| {
                            ui.label(RichText::new("W").color(TEXT_BONE).size(14.0).strong());
                        });
                    ui.add_space(4.0);
                    ui.label(RichText::new("wire").color(TEXT_BONE).size(18.0).strong());
                    ui.label(
                        RichText::new(format!("v{}", snap.version))
                            .color(TEXT_MUTED)
                            .size(11.5)
                            .monospace(),
                    );
                    ui.add_space(8.0);
                    if snap.panic_locked {
                        status_pill(ui, "PANIC LOCKED", STATUS_CRIMSON);
                    } else if snap.running {
                        status_pill(ui, "ENGINE LIVE", STATUS_EMERALD);
                    } else {
                        status_pill(ui, "STOPPED", TEXT_MUTED);
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let btn = egui::Button::new(
                            RichText::new("Open Full Web Dashboard (:5555) ->")
                                .color(TEXT_BONE)
                                .size(12.5)
                                .strong(),
                        )
                        .fill(ACCENT_ORANGE)
                        .stroke(Stroke::new(1.0, ACCENT_ORANGE_HOVER))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(0.0, 32.0));
                        let label = if snap.admin_port == 5555 {
                            btn
                        } else {
                            egui::Button::new(
                                RichText::new(format!(
                                    "Open Web Dashboard (:{}) ->",
                                    snap.admin_port
                                ))
                                .color(TEXT_BONE)
                                .size(12.5)
                                .strong(),
                            )
                            .fill(ACCENT_ORANGE)
                            .stroke(Stroke::new(1.0, ACCENT_ORANGE_HOVER))
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(0.0, 32.0))
                        };
                        if ui.add(label).clicked() {
                            self.open_dashboard(snap.admin_port);
                        }
                    });
                });
            });
    }

    fn draw_sidebar(&mut self, ctx: &egui::Context, snap: &GuiSnapshot) {
        egui::SidePanel::left("wire_nav")
            .resizable(false)
            .exact_width(196.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(12, 14)),
            )
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("CONTROL CENTER")
                        .color(TEXT_DIM)
                        .size(10.5)
                        .strong(),
                );
                ui.add_space(6.0);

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
                    let selected = self.active_tab == tab;
                    let fill = if selected {
                        Color32::from_rgba_unmultiplied(0xFF, 0x4D, 0x00, 30)
                    } else {
                        Color32::TRANSPARENT
                    };
                    let stroke = if selected {
                        Stroke::new(
                            1.0,
                            Color32::from_rgba_unmultiplied(0xFF, 0x4D, 0x00, 110),
                        )
                    } else {
                        Stroke::NONE
                    };
                    let text_color = if selected { TEXT_BONE } else { TEXT_MUTED };

                    let resp = egui::Frame::new()
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 9))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if selected {
                                    let (rect, _) = ui
                                        .allocate_exact_size(Vec2::new(3.0, 14.0), egui::Sense::hover());
                                    ui.painter().rect_filled(rect, CornerRadius::same(2), ACCENT_ORANGE);
                                }
                                ui.label(RichText::new(label).color(text_color).size(13.5).strong());
                                if let Some(b) = badge {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(b)
                                                .color(if selected { ACCENT_ORANGE } else { TEXT_DIM })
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
                        self.active_tab = tab;
                    }
                    ui.add_space(2.0);
                }

                if pending > 0 {
                    ui.add_space(8.0);
                    status_pill(
                        ui,
                        &format!("{pending} APPROVAL PENDING"),
                        STATUS_AMBER,
                    );
                }

                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    egui::Frame::new()
                        .fill(BG_VOID)
                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let state_color = if snap.running {
                                STATUS_EMERALD
                            } else {
                                TEXT_DIM
                            };
                            ui.label(
                                RichText::new(format!("MCP :{}" , snap.mcp_port))
                                    .color(TEXT_BONE)
                                    .size(11.5)
                                    .monospace(),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "RAM {:.1} MB · CPU {:.0}%",
                                    snap.proc_ram_mb, snap.cpu_pct
                                ))
                                .color(state_color)
                                .size(11.0)
                                .monospace(),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "Tunnel: {}",
                                    snap.tunnel_mode.as_str()
                                ))
                                .color(TEXT_MUTED)
                                .size(10.5),
                            );
                        });
                });
            });
    }

    fn draw_approval_banner(&mut self, ui: &mut egui::Ui, snap: &GuiSnapshot) {
        for item in &snap.approvals {
            let bg = Color32::from_rgba_unmultiplied(0xF5, 0x9E, 0x0B, 24);
            accent_card_frame(bg, STATUS_AMBER).show(ui, |ui| {
                ui.horizontal(|ui| {
                    status_pill(ui, "GUARDED ACTION", STATUS_AMBER);
                    ui.label(
                        RichText::new(format!("{} on {}", item.tool, item.route))
                            .color(TEXT_BONE)
                            .strong(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let deny = egui::Button::new(
                            RichText::new("Deny").color(TEXT_BONE).strong(),
                        )
                        .fill(STATUS_CRIMSON)
                        .corner_radius(CornerRadius::same(7));
                        let approve = egui::Button::new(
                            RichText::new("Approve").color(TEXT_BONE).strong(),
                        )
                        .fill(STATUS_EMERALD)
                        .corner_radius(CornerRadius::same(7));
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
                        .small_button(if expanded { "Hide preview" } else { "Show preview" })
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
                            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::same(8))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(&item.diff)
                                        .color(TEXT_BONE)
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
                STATUS_CRIMSON
            } else {
                STATUS_EMERALD
            };
            let bg = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 20);
            accent_card_frame(bg, color).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(msg).color(TEXT_BONE).size(12.5));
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
                let bg = Color32::from_rgba_unmultiplied(0xFF, 0x4D, 0x00, 22);
                accent_card_frame(bg, ACCENT_ORANGE).show(ui, |ui| {
                    ui.label(RichText::new(msg).color(TEXT_BONE).size(12.0));
                });
                ui.add_space(8.0);
            } else {
                self.local_toast = None;
            }
        }
    }

    fn draw_home(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, snap: &GuiSnapshot) {
        // Hero Engine Card
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    let status_text = if snap.running {
                        format!("RUNNING · {}:{}", snap.bind, snap.mcp_port)
                    } else {
                        "STOPPED".to_string()
                    };
                    let color = if snap.running {
                        STATUS_EMERALD
                    } else {
                        TEXT_MUTED
                    };
                    ui.label(RichText::new("ENGINE STATUS").color(TEXT_DIM).size(11.0).strong());
                    ui.add_space(2.0);
                    ui.label(RichText::new(status_text).color(color).size(22.0).strong());
                    ui.label(
                        RichText::new(if snap.running {
                            format!(
                                "Uptime {}s · {} active folder(s) · {} API key(s)",
                                snap.uptime_secs,
                                snap.routes.len(),
                                snap.keys.iter().filter(|k| k.active).count()
                            )
                        } else {
                            "Click Start Engine to bring MCP and the web dashboard online."
                                .to_string()
                        })
                        .color(TEXT_MUTED)
                        .size(12.5),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let toggle_btn = if snap.running {
                        egui::Button::new(
                            RichText::new("Stop Engine").color(TEXT_BONE).size(13.5).strong(),
                        )
                        .fill(BG_ELEVATED)
                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(132.0, 40.0))
                    } else {
                        egui::Button::new(
                            RichText::new("Start Engine").color(TEXT_BONE).size(13.5).strong(),
                        )
                        .fill(STATUS_EMERALD)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(132.0, 40.0))
                    };
                    if ui.add(toggle_btn).clicked() {
                        if snap.running {
                            self.bridge.send(GuiCommand::StopEngine);
                        } else {
                            self.bridge.send(GuiCommand::StartEngine);
                        }
                    }
                });
            });

            ui.add_space(12.0);
            ui.columns(4, |cols| {
                metric_tile(&mut cols[0], "PROCESS RAM", &format!("{:.1} MB", snap.proc_ram_mb));
                metric_tile(&mut cols[1], "CPU LOAD", &format!("{:.1}%", snap.cpu_pct));
                metric_tile(&mut cols[2], "AVG LATENCY", &format!("{:.2} ms", snap.avg_latency_ms));
                metric_tile(&mut cols[3], "REQUESTS", &snap.total_requests.to_string());
            });
        });

        ui.add_space(12.0);

        // Safety Switch Row
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("SAFETY CONTROLS").color(TEXT_DIM).size(11.0).strong());
                    ui.label(
                        RichText::new(match snap.guard_mode {
                            GuardMode::Guarded => {
                                "Guarded mode: AI writes and shell commands wait for your approval."
                            }
                            GuardMode::Turbo => {
                                "Turbo mode: AI edits execute immediately with automatic Undo."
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
                        STATUS_CRIMSON
                    };
                    let panic_btn = egui::Button::new(
                        RichText::new(panic_label).color(TEXT_BONE).size(12.5).strong(),
                    )
                    .fill(panic_fill)
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(160.0, 36.0));
                    if ui.add(panic_btn).clicked() {
                        self.bridge
                            .send(GuiCommand::SetPanic(!snap.panic_locked));
                    }

                    ui.add_space(8.0);
                    let guarded = snap.guard_mode == GuardMode::Guarded;
                    let g_btn = egui::Button::new(
                        RichText::new("Guarded").color(if guarded { TEXT_BONE } else { TEXT_MUTED }).strong(),
                    )
                    .fill(if guarded { STATUS_AMBER } else { BG_ELEVATED })
                    .corner_radius(CornerRadius::same(7))
                    .min_size(Vec2::new(82.0, 34.0));
                    let t_btn = egui::Button::new(
                        RichText::new("Turbo").color(if !guarded { TEXT_BONE } else { TEXT_MUTED }).strong(),
                    )
                    .fill(if !guarded { ACCENT_ORANGE } else { BG_ELEVATED })
                    .corner_radius(CornerRadius::same(7))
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
                    ui.label(RichText::new("QUICK SETUP").color(TEXT_DIM).size(11.0).strong());
                    ui.label(
                        RichText::new("Paste into Gemini CLI, Claude Desktop, or Cursor MCP settings.")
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
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(&snippet).color(TEXT_BONE).size(12.0).monospace());
                });
            if let Some(key) = &snap.newly_created_key {
                ui.add_space(8.0);
                let bg = Color32::from_rgba_unmultiplied(0xFF, 0x4D, 0x00, 18);
                accent_card_frame(bg, ACCENT_ORANGE).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("First-run key generated (shown once):")
                                .color(ACCENT_ORANGE)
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
                    ui.label(RichText::new(key).color(TEXT_BONE).size(12.0).monospace());
                });
            }
        });
    }

    fn draw_folders(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, snap: &GuiSnapshot) {
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("REPO JAILS").color(TEXT_DIM).size(11.0).strong());
                    ui.label(
                        RichText::new("Hard-jail AI tools to specific folders with independent safety toggles.")
                            .color(TEXT_MUTED)
                            .size(12.5),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let add_btn = egui::Button::new(
                        RichText::new("+ Add Folder").color(TEXT_BONE).strong(),
                    )
                    .fill(ACCENT_ORANGE)
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(124.0, 34.0));
                    if ui.add(add_btn).clicked() {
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
                        }
                    }
                });
            });
        });

        ui.add_space(10.0);

        if snap.routes.is_empty() {
            card_frame().show(ui, |ui| {
                ui.label(
                    RichText::new("No folders registered yet. Click '+ Add Folder' to pick a project directory.")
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
                                .color(ACCENT_ORANGE)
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
                                egui::Button::new(RichText::new("Remove").color(STATUS_CRIMSON))
                                    .fill(BG_ELEVATED),
                            )
                            .clicked()
                        {
                            self.bridge.send(GuiCommand::RemoveRoute {
                                slug: r.slug.clone(),
                            });
                        }
                        let url = format!("http://{}:{}/mcp/d/{}", snap.bind, snap.mcp_port, r.slug);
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
            ui.label(RichText::new("CREATE API KEY").color(TEXT_DIM).size(11.0).strong());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Label").color(TEXT_MUTED).size(12.0));
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_key_label)
                        .desired_width(170.0)
                        .hint_text("e.g. cursor-mac"),
                );

                ui.label(RichText::new("Scope").color(TEXT_MUTED).size(12.0));
                egui::ComboBox::from_id_salt("key_scope_select")
                    .selected_text(&self.new_key_scope)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.new_key_scope, "*".to_string(), "* (all folders)");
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

                let create_btn = egui::Button::new(
                    RichText::new("+ Create API Key").color(TEXT_BONE).strong(),
                )
                .fill(ACCENT_ORANGE)
                .corner_radius(CornerRadius::same(8));
                if ui.add(create_btn).clicked() && !self.new_key_label.trim().is_empty() {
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
            let bg = Color32::from_rgba_unmultiplied(0x10, 0xB9, 0x81, 22);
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
                ui.label(RichText::new(created).color(TEXT_BONE).size(13.0).monospace());
            });
        }

        ui.add_space(10.0);

        card_frame().show(ui, |ui| {
            ui.label(RichText::new("VAULT KEYS").color(TEXT_DIM).size(11.0).strong());
            ui.add_space(6.0);
            if snap.keys.is_empty() {
                ui.label(RichText::new("No API keys stored yet.").color(TEXT_MUTED));
                return;
            }
            for k in &snap.keys {
                ui.horizontal(|ui| {
                    let (status_txt, status_col) = if k.revoked {
                        ("REVOKED", STATUS_CRIMSON)
                    } else if k.expired {
                        ("EXPIRED", STATUS_AMBER)
                    } else {
                        ("ACTIVE", STATUS_EMERALD)
                    };
                    status_pill(ui, status_txt, status_col);
                    ui.label(RichText::new(&k.label).color(TEXT_BONE).strong());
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
                                    egui::Button::new(RichText::new("Revoke").color(STATUS_CRIMSON))
                                        .fill(BG_ELEVATED),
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
                ui.label(RichText::new("REMOTE TUNNEL").color(TEXT_DIM).size(11.0).strong());
                let badge_col = match snap.tunnel_state.as_str() {
                    "online" => STATUS_EMERALD,
                    "starting" | "restarting" => STATUS_AMBER,
                    "error" | "missing_binary" => STATUS_CRIMSON,
                    _ => TEXT_MUTED,
                };
                status_pill(ui, &snap.tunnel_state.to_uppercase(), badge_col);
            });
            ui.add_space(8.0);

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
                            .color(if selected { TEXT_BONE } else { TEXT_MUTED })
                            .strong(),
                    )
                    .fill(if selected { ACCENT_ORANGE } else { BG_ELEVATED })
                    .corner_radius(CornerRadius::same(8))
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
                ui.add_space(8.0);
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
                let save_btn = egui::Button::new(
                    RichText::new("Save & Apply Tunnel").color(TEXT_BONE).strong(),
                )
                .fill(ACCENT_ORANGE)
                .corner_radius(CornerRadius::same(8));
                if ui.add(save_btn).clicked() {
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
                ui.label(RichText::new(err).color(STATUS_CRIMSON).size(12.0));
            }
        });

        ui.add_space(12.0);

        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("FLEET MESH NODES").color(TEXT_DIM).size(11.0).strong());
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
                    RichText::new("No remote devices joined yet. Use `wire join` on another machine to link it over QUIC.")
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
                    ui.label(RichText::new(format!("@{}", n.name)).color(TEXT_BONE).strong());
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
            ui.label(RichText::new("DESKTOP PREFERENCES").color(TEXT_DIM).size(11.0).strong());
            ui.add_space(6.0);
            let mut auto = snap.auto_start_engine;
            if ui
                .checkbox(&mut auto, "Auto-Start Engine when opening wire desktop app")
                .changed()
            {
                self.bridge.send(GuiCommand::SetAutoStart(auto));
            }
            ui.add_space(6.0);
            if ui.button("Install Background Service (Auto-Start on Login)").clicked() {
                self.bridge.send(GuiCommand::InstallService);
            }
        });

        ui.add_space(10.0);

        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new("MOBILE PUSH WEBHOOK")
                    .color(TEXT_DIM)
                    .size(11.0)
                    .strong(),
            );
            ui.label(
                RichText::new("Get alerted on ntfy.sh, Discord, or Slack when an AI requests approval.")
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
                        .size(11.0)
                        .strong(),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let btn = egui::Button::new(
                        RichText::new(if snap.doctor_running {
                            "Running..."
                        } else {
                            "Run Diagnostics"
                        })
                        .color(TEXT_BONE)
                        .strong(),
                    )
                    .fill(ACCENT_ORANGE)
                    .corner_radius(CornerRadius::same(8));
                    if ui.add_enabled(!snap.doctor_running, btn).clicked() {
                        self.bridge.send(GuiCommand::RunDoctor);
                    }
                });
            });
            ui.add_space(8.0);
            if snap.doctor_rows.is_empty() {
                ui.label(
                    RichText::new("Click 'Run Diagnostics' to check config, vault key, ports, sandbox, and warm shell latency.")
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
                        ui.label(RichText::new(&row.name).color(TEXT_BONE).monospace());
                        status_pill(ui, &row.status, col);
                        ui.label(RichText::new(&row.detail).color(TEXT_MUTED).size(12.0));
                        ui.end_row();
                    }
                });
        });
    }
}

fn metric_tile(ui: &mut egui::Ui, label: &str, value: &str) {
    egui::Frame::new()
        .fill(BG_VOID)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(label).color(TEXT_DIM).size(10.5).strong());
            ui.add_space(2.0);
            ui.label(RichText::new(value).color(TEXT_BONE).size(16.0).monospace().strong());
        });
}

impl eframe::App for WireGuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let snap = self.bridge.snapshot();
        self.draw_header(ctx, &snap);
        self.draw_sidebar(ctx, &snap);

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG_VOID).inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    self.draw_approval_banner(ui, &snap);
                    self.draw_toast(ui, &snap);
                    match self.active_tab {
                        GuiTab::Home => self.draw_home(ctx, ui, &snap),
                        GuiTab::Folders => self.draw_folders(ctx, ui, &snap),
                        GuiTab::Keys => self.draw_keys(ctx, ui, &snap),
                        GuiTab::Tunnel => self.draw_tunnel(ctx, ui, &snap),
                        GuiTab::Settings => self.draw_settings(ui, &snap),
                    }
                });
            });

        ctx.request_repaint_after(Duration::from_millis(450));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.bridge.send(GuiCommand::Shutdown);
    }
}
