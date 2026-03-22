mod editor;
mod viewport;

use gpui::*;

use editor::LayoutEditor;

actions!(
    rlayout,
    [
        Quit,
        NewFile,
        Undo,
        Redo,
        DeleteSelected,
        ZoomIn,
        ZoomOut,
        ZoomFit,
        OpenFile,
        SaveFile,
        SaveFileAs,
        SaveFileAsGds,
        SaveFileAsOasis,
        SetLightTheme,
        SetDarkTheme,
        SelectAll,
        DeselectAll,
    ]
);

fn main() {
    Application::new().run(|cx: &mut App| {
        cx.set_menus(build_app_menus());

        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-n", NewFile, None),
            KeyBinding::new("cmd-z", Undo, None),
            KeyBinding::new("cmd-shift-z", Redo, None),
            KeyBinding::new("backspace", DeleteSelected, None),
            KeyBinding::new("delete", DeleteSelected, None),
            KeyBinding::new("cmd-=", ZoomIn, None),
            KeyBinding::new("cmd--", ZoomOut, None),
            KeyBinding::new("cmd-0", ZoomFit, None),
            KeyBinding::new("cmd-o", OpenFile, None),
            KeyBinding::new("cmd-s", SaveFile, None),
            KeyBinding::new("cmd-shift-s", SaveFileAs, None),
            KeyBinding::new("cmd-a", SelectAll, None),
            KeyBinding::new("escape", DeselectAll, None),
        ]);

        cx.on_action(|_: &Quit, cx| {
            cx.quit();
        });

        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(size(px(1200.), px(800.)), cx)),
            titlebar: Some(TitlebarOptions {
                title: Some("RLayout - GDSII Editor".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        cx.open_window(window_options, |window, cx| {
            let editor = cx.new(|cx| LayoutEditor::new(cx));
            window.focus(&editor.focus_handle(cx));
            editor
        })
        .ok();
    });
}

fn build_app_menus() -> Vec<Menu> {
    vec![
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("New", NewFile),
                MenuItem::action("Open Layout...", OpenFile),
                MenuItem::separator(),
                MenuItem::action("Save", SaveFile),
                MenuItem::action("Save As...", SaveFileAs),
                MenuItem::action("Save As GDSII...", SaveFileAsGds),
                MenuItem::action("Save As OASIS...", SaveFileAsOasis),
                MenuItem::separator(),
                MenuItem::action("Quit", Quit),
            ],
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::action("Undo", Undo),
                MenuItem::action("Redo", Redo),
                MenuItem::separator(),
                MenuItem::action("Delete", DeleteSelected),
                MenuItem::separator(),
                MenuItem::action("Select All", SelectAll),
                MenuItem::action("Deselect All", DeselectAll),
            ],
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Zoom In", ZoomIn),
                MenuItem::action("Zoom Out", ZoomOut),
                MenuItem::action("Zoom Fit", ZoomFit),
                MenuItem::separator(),
                MenuItem::action("Light Theme", SetLightTheme),
                MenuItem::action("Dark Theme", SetDarkTheme),
            ],
        },
    ]
}
