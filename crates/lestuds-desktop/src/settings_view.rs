//! Native connection and capture settings.
//!
//! Every card reads the GPUI-free [`crate::settings::SettingsUi`] snapshot.
//! Actions call the shell's background helpers, which move the disk work to the
//! background executor and apply the new redacted snapshot on the render thread.

use gpui::prelude::*;
use gpui::{div, rgb, AnyElement, Context, IntoElement};

use lestuds_desktop::settings::{
    command_kind_label, offline_settings_warning, port_note, remove_origin_help,
    rotate_confirmation, CommandField, PortNote, SectionCommandRow,
};
use lestuds_store::config::{ReaderFontSize, ReaderLineWidth};
use lestuds_store::RunKind;

use crate::{action_button, Shell};

#[allow(clippy::too_many_lines)]
pub fn render(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let ui = &shell.settings_ui;
    let Some(state) = ui.state.clone() else {
        return div()
            .p_6()
            .text_color(rgb(0x9a_9a9a))
            .child(
                ui.error
                    .clone()
                    .unwrap_or_else(|| "Loading settings…".to_owned()),
            )
            .into_any_element();
    };

    let (connection, connection_color) = shell.hosted.addr().map_or_else(
        || ("Unavailable".to_owned(), rgb(0xf0_a0a0)),
        |addr| {
            (
                format!("Running on 127.0.0.1:{}", addr.port()),
                rgb(0x9f_c97a),
            )
        },
    );
    let bound_port = shell.hosted.addr().map(|addr| addr.port());
    let note = match port_note(state.port, bound_port) {
        PortNote::RunningSame => "The running server already uses this port.",
        PortNote::RestartRequired => {
            "Restart lestuds to apply the configured port; make sure it is free."
        }
        PortNote::Unavailable => {
            "The API is not serving. Fix the configured port, then restart lestuds."
        }
    };
    let serving = bound_port.is_some();
    let warning = offline_settings_warning(serving);
    let default_section = state.default_section.map_or_else(
        || "Inbox (no lane remembered)".to_owned(),
        |id| {
            shell
                .controller
                .sections()
                .iter()
                .find(|section| section.id == id)
                .map_or_else(
                    || "Unknown lane (archived?)".to_owned(),
                    |section| section.name.clone(),
                )
        },
    );

    let port_display = if ui.port_editing {
        format!("{}▌", ui.port_input)
    } else {
        state.port.to_string()
    };
    let port_color = if ui.port_editing {
        rgb(0xee_eeee)
    } else {
        rgb(0xcf_cfcf)
    };

    let mut origins = div().flex().flex_col().gap_2();
    if state.paired_origins.is_empty() {
        origins = origins.child(
            div()
                .text_sm()
                .text_color(rgb(0x9a_9a9a))
                .child("No browser extensions are paired."),
        );
    }
    for origin in state.paired_origins.clone() {
        let Some(target) = ui.remove_origin_target(&origin) else {
            continue;
        };
        origins = origins.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(0x1d_1d1d))
                .child(div().text_sm().text_color(rgb(0xf0_d080)).child(origin))
                .child(action_button(
                    "Remove",
                    format!("remove-origin-{target}"),
                    cx,
                    move |this, cx| {
                        this.settings_remove_origin_async(target.clone(), cx);
                    },
                )),
        );
    }

    let rotation = if ui.confirm_rotate {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(rgb(0x3a_1a1a))
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0xf0_c0c0))
                    .child(rotate_confirmation(serving)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(action_button("Cancel", "cancel-rotate", cx, |this, cx| {
                        this.settings_cancel_rotate(cx);
                    }))
                    .child(action_button(
                        "Rotate token",
                        "confirm-rotate",
                        cx,
                        |this, cx| {
                            this.settings_rotate_async(cx);
                        },
                    )),
            )
    } else {
        div().flex().flex_row().gap_2().child(action_button(
            "Rotate token…",
            "rotate-token",
            cx,
            |this, cx| {
                this.settings_request_rotate(cx);
            },
        ))
    };

    let auto_label = if state.auto_file { "On" } else { "Off" };
    let auto_target = ui.auto_file_target().unwrap_or(false);

    let mut column = div()
        .id("settings-scroll")
        .flex()
        .flex_col()
        .gap_4()
        .p_4()
        .flex_1()
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(div().text_lg().child("Settings"))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x8a_8a8a))
                        .child("Connection and capture · Esc returns to the bench"),
                ),
        );

    if let Some(warning) = warning {
        column = column.child(
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(0x3a_321a))
                .text_sm()
                .text_color(rgb(0xf0_d080))
                .child(warning),
        );
    }

    column = column
        .child(
            card("Connection")
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(div().text_sm().text_color(rgb(0x9a_9a9a)).child("API"))
                        .child(
                            div()
                                .text_sm()
                                .text_color(connection_color)
                                .child(connection),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(div().text_sm().text_color(rgb(0x9a_9a9a)).child("Port"))
                        .child(
                            div()
                                .id("settings-port")
                                .track_focus(&shell.settings_port_focus)
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(0x24_2424))
                                .text_sm()
                                .text_color(port_color)
                                .child(port_display)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.settings_begin_port_edit(window, cx);
                                })),
                        )
                        .when(ui.port_editing, |row| {
                            row.child(action_button("Save", "save-port", cx, |this, cx| {
                                this.settings_set_port_async(cx);
                            }))
                            .child(action_button("Cancel", "cancel-port", cx, |this, cx| {
                                this.settings_cancel_port_edit(cx);
                            }))
                        })
                        .when(!ui.port_editing, |row| {
                            row.child(action_button("Edit", "edit-port", cx, |this, cx| {
                                this.settings_ui.begin_port_edit();
                                cx.notify();
                            }))
                        }),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x8a_8a8a))
                        .child("Loopback only (127.0.0.1)."),
                )
                .child(div().text_sm().text_color(rgb(0xf0_d080)).child(note)),
        )
        .child(
            card("Browser token")
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(div().text_sm().text_color(rgb(0x9a_9a9a)).child("Token"))
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(0xcf_cfcf))
                                .child(format!("•••• {}", state.token_tail)),
                        )
                        .child(action_button("Copy", "copy-token", cx, |this, cx| {
                            this.settings_copy_token(cx);
                        })),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x8a_8a8a))
                        .child(
                            "Copy only for a trusted paired extension or CLI client. \
                             The full token never appears here.",
                        ),
                )
                .child(rotation),
        )
        .child(
            card("Paired browsers")
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x8a_8a8a))
                        .child(remove_origin_help(serving)),
                )
                .child(origins),
        )
        .child(
            card("Capture")
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(0x9a_9a9a))
                                .child("Auto-file captures"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(if state.auto_file {
                                    rgb(0x9f_c97a)
                                } else {
                                    rgb(0x9a_9a9a)
                                })
                                .child(auto_label),
                        )
                        .child(action_button(
                            if state.auto_file { "Turn off" } else { "Turn on" },
                            "toggle-auto-file",
                            cx,
                            move |this, cx| {
                                this.settings_toggle_auto_file(auto_target, cx);
                            },
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(0x9a_9a9a))
                                .child("Default section"),
                        )
                        .child(div().text_sm().text_color(rgb(0xcf_cfcf)).child(default_section)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x8a_8a8a))
                        .child("Auto-file sends captures to the last used lane; with it off they land in the inbox."),
                ),
        )
        .child(calendar_card(shell, cx))
        .child(reader_card(shell, cx))
        .child(section_focus_card(shell, cx))
        .child(backup_card(shell, cx));

    let commands = &ui.section_commands;
    let mut commands_card = card("Section commands")
        .track_focus(&shell.settings_command_focus)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .text_sm()
                .text_color(rgb(0x8a_8a8a))
                .child(
                    "Commands run directly as argv, with no shell. Each field splits on whitespace \
                     only: quotes are literal and there is no quoting or escaping.",
                )
                .child(
                    "A bare executable name is resolved through PATH; absolute paths are allowed, \
                     and a relative path containing a separator is rejected. Saving an empty field \
                     clears that command.",
                )
                .child(
                    "Each run receives LESTUDS_API_URL, LESTUDS_TOKEN, LESTUDS_RUN_ID, \
                     LESTUDS_SECTION and LESTUDS_SECTION_KIND.",
                )
                .child(
                    "Section commands share config.json with pairing and serve settings; lestuds \
                     assumes one process writes it. A separately running `lestuds serve` keeps its \
                     old snapshot until it restarts.",
                ),
        );
    if commands.rows().is_empty() {
        commands_card = commands_card.child(
            div()
                .text_sm()
                .text_color(rgb(0x9a_9a9a))
                .child("No sections yet."),
        );
    }
    for row in commands.rows() {
        let mut row_box = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(rgb(0x1d_1d1d))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0xee_eeee))
                            .child(row.name.clone()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x7a_7a7a))
                            .child(row.section.to_string()),
                    ),
            )
            .child(command_editor_row(shell, cx, row, RunKind::Refresh))
            .child(command_editor_row(shell, cx, row, RunKind::Audit));
        if let Some(error) = &row.error {
            row_box = row_box.child(
                div()
                    .text_sm()
                    .text_color(rgb(0xf0_a0a0))
                    .child(error.clone()),
            );
        }
        if let Some(notice) = &row.notice {
            row_box = row_box.child(
                div()
                    .text_sm()
                    .text_color(rgb(0x9f_c97a))
                    .child(notice.clone()),
            );
        }
        commands_card = commands_card.child(row_box);
    }
    column = column.child(commands_card);

    if let Some(error) = &ui.error {
        column = column.child(
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(0x3a_1a1a))
                .text_sm()
                .text_color(rgb(0xf0_a0a0))
                .child(error.clone()),
        );
    }
    if let Some(notice) = &ui.notice {
        column = column.child(
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(0x3a_321a))
                .text_sm()
                .text_color(rgb(0xf0_d080))
                .child(notice.clone()),
        );
    }

    column.into_any_element()
}

#[allow(clippy::too_many_lines)]
fn command_editor_row(
    shell: &Shell,
    cx: &Context<Shell>,
    row: &SectionCommandRow,
    kind: RunKind,
) -> AnyElement {
    let field = CommandField {
        section: row.section,
        kind,
    };
    let active = shell.settings_ui.section_commands.active() == Some(field);
    let input = row.input(kind);
    let display = if active {
        format!("{input}▌")
    } else if input.is_empty() {
        "No command".to_owned()
    } else {
        input.to_owned()
    };
    let color = if active {
        rgb(0xee_eeee)
    } else if input.is_empty() {
        rgb(0x8a_8a8a)
    } else {
        rgb(0xcf_cfcf)
    };
    let kind_slug = match kind {
        RunKind::Refresh => "refresh",
        RunKind::Audit => "audit",
    };
    let editor = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(0x9a_9a9a))
                                .child(command_kind_label(kind)),
                        )
                        .when(row.is_dirty(kind), |label| {
                            label.child(div().text_sm().text_color(rgb(0xf0_d080)).child("unsaved"))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(action_button(
                            "Save",
                            format!("save-command-{}-{kind_slug}", row.section),
                            cx,
                            move |this, cx| {
                                this.settings_save_command_async(field, cx);
                            },
                        ))
                        .child(action_button(
                            "Clear",
                            format!("clear-command-{}-{kind_slug}", row.section),
                            cx,
                            move |this, cx| {
                                this.settings_clear_command_async(field, cx);
                            },
                        )),
                ),
        )
        .child(
            div()
                .id(gpui::SharedString::from(format!(
                    "command-{}-{kind_slug}",
                    row.section
                )))
                .px_2()
                .py_1()
                .rounded_md()
                .bg(rgb(0x24_2424))
                .text_sm()
                .text_color(color)
                .child(display)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.settings_begin_command_edit(field, window, cx);
                })),
        )
        .when(row.is_lossy(kind), |editor| {
            editor.child(div().text_sm().text_color(rgb(0xf0_d080)).child(
                "Stored argv contains whitespace or an empty value. \
                         Save without editing keeps it unchanged; editing replaces it.",
            ))
        });
    editor.into_any_element()
}

fn reader_card(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let mut sizes = div().flex().flex_row().items_center().gap_2();
    for size in ReaderFontSize::ALL {
        let selected = shell.controller.reader_font_size() == size;
        sizes = sizes.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .child(action_button(
                    size.label(),
                    format!("reader-font-{}", size.label()),
                    cx,
                    move |this, cx| {
                        this.settings_set_reader_font(size, cx);
                    },
                ))
                // Always reserve the marker row so selected and unselected cells align.
                .child(
                    div()
                        .text_sm()
                        .text_color(if selected {
                            rgb(0x9f_c97a)
                        } else {
                            rgb(0x20_2020)
                        })
                        .child("●"),
                ),
        );
    }
    let mut widths = div().flex().flex_row().items_center().gap_2();
    for width in ReaderLineWidth::ALL {
        let selected = shell.controller.reader_line_width() == width;
        widths = widths.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .child(action_button(
                    width.label(),
                    format!("reader-width-{}", width.label()),
                    cx,
                    move |this, cx| {
                        this.settings_set_reader_width(width, cx);
                    },
                ))
                // Always reserve the marker row so selected and unselected cells align.
                .child(
                    div()
                        .text_sm()
                        .text_color(if selected {
                            rgb(0x9f_c97a)
                        } else {
                            rgb(0x20_2020)
                        })
                        .child("●"),
                ),
        );
    }
    card("Reader")
        .child(
            div()
                .text_sm()
                .text_color(rgb(0x8a_8a8a))
                .child("Typography applies immediately and is kept across items and restarts."),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x9a_9a9a))
                        .child("Text size"),
                )
                .child(sizes),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x9a_9a9a))
                        .child("Line width"),
                )
                .child(widths),
        )
        .into_any_element()
}

fn section_focus_card(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let mut rows = div().flex().flex_col().gap_2();
    if shell.controller.sections().is_empty() {
        rows = rows.child(
            div()
                .text_sm()
                .text_color(rgb(0x9a_9a9a))
                .child("No sections yet."),
        );
    }
    for section in shell.controller.sections() {
        let section_id = section.id;
        let focused = section.is_focus;
        rows = rows.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(0x1d_1d1d))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(0xee_eeee))
                                .child(section.name.clone()),
                        )
                        .when(focused, |label| {
                            label.child(div().text_sm().text_color(rgb(0x9f_c97a)).child("★ focus"))
                        }),
                )
                .child(action_button(
                    if focused { "Clear focus" } else { "Focus" },
                    format!("focus-{section_id}"),
                    cx,
                    move |this, cx| {
                        this.settings_toggle_section_focus(section_id, cx);
                    },
                )),
        );
    }
    card("Section focus")
        .child(
            div()
                .text_sm()
                .text_color(rgb(0x8a_8a8a))
                .child("Exactly one lane can be the focus; clicking the active star clears it."),
        )
        .child(rows)
        .into_any_element()
}

fn backup_card(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let backup = &shell.backup_ui;
    let running = backup.running;
    let mut card = card("Backup")
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x9a_9a9a))
                        .child("Last backup"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0xcf_cfcf))
                        .child(backup.last_backup_label()),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x9a_9a9a))
                        .child("Retention"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0xcf_cfcf))
                        .child(format!("Newest {} backups", backup.retention)),
                ),
        )
        .child(div().text_sm().text_color(rgb(0x8a_8a8a)).child(
            "A verified copy is written to the data folder's backups directory. \
                     The app checks on start and once a day while running; opening \
                     Settings only reloads this list. Failures appear here and never \
                     block the rest of the app.",
        ));
    if let Some(warning) = backup.warning.clone() {
        card = card.child(div().text_sm().text_color(rgb(0xf0_c674)).child(warning));
    }
    if let Some(error) = backup.error.clone() {
        card = card.child(div().text_sm().text_color(rgb(0xf0_a0a0)).child(error));
    }
    card.child(action_button(
        if running {
            "Backing up…"
        } else {
            "Back up now"
        },
        "backup-now",
        cx,
        |this, cx| {
            this.backup_now_async(cx);
        },
    ))
    .into_any_element()
}

fn calendar_card(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let enabled = shell.controller.calendar_enabled();
    let status = shell.controller.calendar_status();
    let target = !enabled;
    card("Calendar")
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x9a_9a9a))
                        .child("Use calendar free/busy to suggest the moment"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(if enabled {
                            rgb(0x9f_c97a)
                        } else {
                            rgb(0x9a_9a9a)
                        })
                        .child(status),
                )
                .child(action_button(
                    if enabled { "Turn off" } else { "Turn on" },
                    "toggle-calendar",
                    cx,
                    move |this, cx| {
                        this.settings_toggle_calendar(target, cx);
                    },
                )),
        )
        .child(
            div().text_sm().text_color(rgb(0x8a_8a8a)).child(
                "Reads only when you are busy, on this Mac. Event titles and details are never read or stored.",
            ),
        )
        .into_any_element()
}

fn card(title: &str) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(rgb(0x2a_2a2a))
        .bg(rgb(0x1a_1a1a))
        .child(
            div()
                .text_base()
                .font_weight(gpui::FontWeight::BOLD)
                .child(title.to_owned()),
        )
}
