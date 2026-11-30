//! Native connection and capture settings.
//!
//! Every card reads [`crate::settings::SettingsState`] only. Actions call the shell's
//! background helpers, which move the disk work to the background executor and apply
//! the new redacted snapshot on the render thread.

use gpui::prelude::*;
use gpui::{div, rgb, AnyElement, Context, IntoElement};

use crate::{action_button, Shell};

#[allow(clippy::too_many_lines)]
pub fn render(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let Some(state) = shell.settings_state.clone() else {
        return div()
            .p_6()
            .text_color(rgb(0x9a_9a9a))
            .child(
                shell
                    .settings_error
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
    let restart_note = if lestuds_desktop::settings::SettingsService::port_requires_restart(
        state.port, bound_port,
    ) {
        "Restart lestuds to apply the configured port."
    } else {
        "The running server already uses this port."
    };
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

    let port_display = if shell.settings_port_editing {
        let cursor = "▌";
        format!("{}{cursor}", shell.settings_port_input)
    } else {
        state.port.to_string()
    };
    let port_color = if shell.settings_port_editing {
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
        let target = origin.clone();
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

    let rotation = if shell.settings_confirm_rotate {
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
                    .child("Rotate the token? Extensions using the old token must pair again."),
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
    let auto_target = !state.auto_file;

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
        )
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
                        .when(shell.settings_port_editing, |row| {
                            row.child(action_button("Save", "save-port", cx, |this, cx| {
                                this.settings_set_port_async(cx);
                            }))
                            .child(action_button("Cancel", "cancel-port", cx, |this, cx| {
                                this.settings_cancel_port_edit(cx);
                            }))
                        })
                        .when(!shell.settings_port_editing, |row| {
                            row.child(action_button("Edit", "edit-port", cx, |this, cx| {
                                this.settings_port_input = this
                                    .settings_state
                                    .as_ref()
                                    .map_or_else(String::new, |state| state.port.to_string());
                                this.settings_port_editing = true;
                                cx.notify();
                            }))
                        }),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x8a_8a8a))
                        .child("Loopback only (127.0.0.1). "),
                )
                .child(div().text_sm().text_color(rgb(0xf0_d080)).child(restart_note)),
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
                        .child("Copy only into the paired extension. The full token never appears here."),
                )
                .child(rotation),
        )
        .child(
            card("Paired browsers")
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x8a_8a8a))
                        .child("Remove an origin to revoke its access immediately."),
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
        );

    if let Some(error) = &shell.settings_error {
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
    if let Some(notice) = &shell.settings_notice {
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
