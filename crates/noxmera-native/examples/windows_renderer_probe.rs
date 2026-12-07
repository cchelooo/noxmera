//! Native DirectX path rendering/resize regression, no network or user data.
//! Requires an explicit new output directory. Uses hidden native windows.
#[cfg(windows)]
fn main() {
    use gpui::{
        AppContext, Bounds, Context, PathBuilder, Render, Window, WindowBounds, WindowOptions,
        canvas, div, point, prelude::*, px, rgb, size,
    };
    use std::{path::PathBuf, time::Duration};

    struct Fixture {
        paths: bool,
    }
    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().bg(rgb(0x111111)).when(self.paths, |el| {
                el.child(
                    canvas(
                        |_, _, _| (),
                        |bounds, _, window, _| {
                            let mut path = PathBuilder::fill();
                            path.move_to(bounds.origin + point(px(20.), px(20.)));
                            path.line_to(bounds.origin + point(px(140.), px(20.)));
                            path.line_to(bounds.origin + point(px(20.), px(140.)));
                            window.paint_path(path.build().unwrap(), rgb(0xe04020));
                        },
                    )
                    .size_full(),
                )
            })
        }
    }

    let output = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .expect("new output directory required"),
    );
    std::fs::create_dir(&output).expect("output directory must be new");
    gpui_platform::application().run(move |cx| {
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        let window = cx
            .open_window(
                WindowOptions {
                    show: false,
                    focus: false,
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(320.), px(240.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| Fixture { paths: false }),
            )
            .unwrap();
        cx.spawn(async move |cx| {
            for (index, (paths, width, height)) in [
                (false, 320., 240.),
                (true, 320., 240.),
                (false, 320., 240.),
                (true, 640., 480.),
                (true, 280., 200.),
                (false, 280., 200.),
                (true, 320., 240.),
            ]
            .into_iter()
            .enumerate()
            {
                window
                    .update(cx, |view, window, cx| {
                        view.paths = paths;
                        window.resize(size(px(width), px(height)));
                        cx.notify();
                    })
                    .unwrap();
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                cx.update_window(window.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                    let image = window.render_to_image().unwrap();
                    let colored = image
                        .pixels()
                        .filter(|p| p[0] > 100 && p[0] > p[1].saturating_add(40))
                        .count();
                    assert_eq!(colored > 500, paths, "stage {index}: path pixels={colored}");
                    image
                        .save(output.join(format!("{index}-{paths}.png")))
                        .unwrap();
                })
                .unwrap();
            }
            window.update(cx, |_, w, _| w.remove_window()).unwrap();
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            cx.update(|cx| cx.quit());
            println!("7 native DirectX captures passed: paths/no paths, release, resize, recreate");
        })
        .detach();
    });
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Windows-only renderer probe");
}
