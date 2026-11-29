//! The native lestuds desktop entry point.

#[cfg(not(target_os = "macos"))]
fn main() -> std::io::Result<()> {
    Err(std::io::Error::other("lestuds-desktop requires macOS"))
}

#[cfg(target_os = "macos")]
fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use std::io::Write;

    use gpui::{
        div, App, AppContext, Application, Context, IntoElement, Render, TitlebarOptions, Window,
    };
    use lestuds_desktop::DesktopService;
    use lestuds_store::paths;

    struct Shell {
        _service: DesktopService,
    }

    impl Render for Shell {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    let app = Application::new();
    // Open and migrate before showing a window, with SQLite work on the background executor.
    let executor = app.background_executor();
    let service = executor.block(executor.spawn(async {
        let home = paths::resolve_home()?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(DesktopService::open(&home)?)
    }))?;
    app.run(move |cx: &mut App| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let options = gpui::WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("lestuds".into()),
                ..TitlebarOptions::default()
            }),
            ..gpui::WindowOptions::default()
        };
        match cx.open_window(options, |_, cx| cx.new(|_| Shell { _service: service })) {
            Ok(_) => cx.activate(false),
            Err(error) => {
                let _ = writeln!(std::io::stderr().lock(), "open lestuds window: {error:#}");
                cx.quit();
            }
        }
    });

    Ok(())
}
