use super::*;
use crate::layout::WIDTHS;

const FILE_SCREEN: Screen = Screen {
    area: Area::sized(0.0, 0.0, 1000.0, 800.0),
    scale: 1.0,
};

fn editor(purpose: Purpose) -> Editor {
    let screens = vec![
        Screen {
            area: Area::sized(0.0, 0.0, 800.0, 600.0),
            scale: 1.0,
        },
        Screen {
            area: Area::sized(800.0, 0.0, 800.0, 600.0),
            scale: 1.0,
        },
    ];
    Editor::for_screens(Picture::new(1600, 600, Vec::new()), screens, purpose)
}

fn drag(editor: &mut Editor, from: (f32, f32), to: (f32, f32)) -> Option<Command> {
    let panels = editor.panels(&WIDTHS);
    let pressed = editor.press(Point::new(from.0, from.1), panels.as_ref());
    editor.drag_to(Point::new(to.0, to.1), panels.as_ref());
    pressed.or(editor.release())
}

fn click(editor: &mut Editor, button: Button) -> Option<Command> {
    let area = editor.panels(&WIDTHS).unwrap().area_of(button).unwrap();
    let point = (area.center().x, area.center().y);
    drag(editor, point, point)
}

fn selected() -> Editor {
    let mut editor = editor(Purpose::Edit);
    drag(&mut editor, (400.0, 400.0), (100.0, 100.0));
    editor
}

#[test]
fn selection_is_drawn_in_any_direction() {
    let editor = selected();
    assert_eq!(
        editor.selection,
        Some(Area::sized(100.0, 100.0, 300.0, 300.0))
    );
}

#[test]
fn selection_reaches_the_last_pixel_of_a_screen() {
    for (from, to, expected) in [
        (
            (1500.0, 500.0),
            (1599.0, 599.0),
            (1500.0, 500.0, 100.0, 100.0),
        ),
        ((700.0, 0.0), (799.0, 599.0), (700.0, 0.0, 100.0, 600.0)),
        ((700.0, 0.0), (798.0, 598.0), (700.0, 0.0, 98.0, 598.0)),
    ] {
        let mut editor = editor(Purpose::Edit);
        drag(&mut editor, from, to);
        let (left, top, width, height) = expected;
        assert_eq!(
            editor.selection,
            Some(Area::sized(left, top, width, height))
        );
    }
}

#[test]
fn pulled_border_reaches_the_side_of_a_screen() {
    for (from, to, expected) in [
        ((404.0, 250.0), (799.0, 250.0), (100.0, 100.0, 700.0, 300.0)),
        ((95.0, 250.0), (0.0, 250.0), (0.0, 100.0, 400.0, 300.0)),
        ((95.0, 95.0), (0.0, 0.0), (0.0, 0.0, 400.0, 400.0)),
        (
            (404.0, 404.0),
            (1599.0, 599.0),
            (100.0, 100.0, 1500.0, 500.0),
        ),
    ] {
        let mut editor = selected();
        drag(&mut editor, from, to);
        let (left, top, width, height) = expected;
        assert_eq!(
            editor.selection,
            Some(Area::sized(left, top, width, height))
        );
    }
}

#[test]
fn click_without_moving_selects_nothing() {
    let mut editor = editor(Purpose::Edit);
    assert_eq!(drag(&mut editor, (50.0, 50.0), (50.0, 50.0)), None);
    assert_eq!(editor.selection, None);
    assert_eq!(editor.press_key(Key::Copy), None);
}

fn drawn(tool: Tool, from: (f32, f32), to: (f32, f32)) -> Editor {
    let mut editor = selected();
    click(&mut editor, Button::Tool(tool));
    drag(&mut editor, from, to);
    editor
}

fn area_of_first(editor: &Editor) -> Area {
    editor.shapes[0].area()
}

#[test]
fn new_shape_is_moved_and_stretched_at_once() {
    let mut editor = drawn(Tool::Blur, (150.0, 150.0), (250.0, 200.0));
    drag(&mut editor, (200.0, 170.0), (220.0, 200.0));
    let moved = Area::sized(170.0, 180.0, 100.0, 50.0);
    assert_eq!(area_of_first(&editor), moved);
    drag(&mut editor, (275.0, 235.0), (295.0, 245.0));
    let stretched = Area::sized(170.0, 180.0, 120.0, 60.0);
    assert_eq!(area_of_first(&editor), stretched);
    assert_eq!(editor.shapes.len(), 1);

    editor.press_key(Key::Undo);
    assert_eq!(area_of_first(&editor), moved);
    editor.press_key(Key::Undo);
    editor.press_key(Key::Undo);
    assert!(editor.shapes.is_empty());
    editor.press_key(Key::Undo);
}

#[test]
fn dot_with_a_slipped_hand_is_moved_and_not_stretched() {
    let mut editor = drawn(Tool::Pencil, (200.0, 200.0), (201.0, 200.0));
    drag(&mut editor, (200.0, 200.0), (240.0, 240.0));
    let moved = Area::sized(240.0, 240.0, 1.0, 0.0);
    assert_eq!(area_of_first(&editor), moved);
}

#[test]
fn slipped_click_on_a_shrunk_file_draws_nothing() {
    let mut editor = Editor::for_file(Picture::new(4000, 1000, Vec::new()), FILE_SCREEN);
    drag(&mut editor, (500.0, 400.0), (501.0, 401.0));
    assert!(editor.shapes.is_empty());
}

#[test]
fn arrow_is_turned_by_its_end() {
    let mut editor = drawn(Tool::Arrow, (150.0, 150.0), (250.0, 150.0));
    drag(&mut editor, (250.0, 150.0), (250.0, 250.0));
    let expected = Area::around(Point::new(150.0, 150.0), Point::new(250.0, 250.0));
    assert_eq!(area_of_first(&editor), expected);
}

#[test]
fn older_shape_is_chosen_with_the_move_tool() {
    let mut editor = drawn(Tool::Line, (150.0, 150.0), (250.0, 150.0));
    click(&mut editor, Button::Tool(Tool::Rectangle));
    drag(&mut editor, (120.0, 120.0), (300.0, 300.0));
    click(&mut editor, Button::Tool(Tool::Move));
    assert_eq!(editor.chosen, None);
    drag(&mut editor, (200.0, 151.0), (200.0, 171.0));
    assert_eq!(editor.chosen, Some(0));
    assert_eq!(area_of_first(&editor).top, 170.0);
    drag(&mut editor, (200.0, 250.0), (210.0, 250.0));
    assert_eq!(editor.chosen, Some(1));
    let selection = editor.selection;
    drag(&mut editor, (350.0, 350.0), (340.0, 350.0));
    assert_eq!(editor.chosen, None);
    assert_ne!(editor.selection, selection);
}

#[test]
fn chosen_shape_is_removed_and_returned() {
    let mut editor = drawn(Tool::Oval, (150.0, 150.0), (250.0, 200.0));
    editor.press_key(Key::Delete);
    assert!(editor.shapes.is_empty());
    editor.press_key(Key::Delete);
    editor.press_key(Key::Undo);
    assert_eq!(editor.shapes.len(), 1);
}

#[test]
fn numbers_go_on_after_the_greatest_one() {
    let mut editor = selected();
    click(&mut editor, Button::Tool(Tool::Number));
    for x in [130.0, 200.0, 270.0] {
        drag(&mut editor, (x, 150.0), (x, 150.0));
    }
    click(&mut editor, Button::Tool(Tool::Move));
    drag(&mut editor, (200.0, 150.0), (200.0, 150.0));
    editor.press_key(Key::Delete);
    click(&mut editor, Button::Tool(Tool::Number));
    drag(&mut editor, (330.0, 150.0), (330.0, 150.0));
    assert!(matches!(editor.shapes[2], Shape::Number { value: 4, .. }));
}

#[test]
fn color_and_size_are_typed_and_change_the_chosen_shape() {
    let mut editor = drawn(Tool::Oval, (150.0, 150.0), (250.0, 200.0));
    click(&mut editor, Button::Palette);
    for (field, text, color, thickness) in [
        (Field::Hex, "#00aaFFzz", 0x0000_AAFF, 4.0),
        (Field::Channel(0), "300", 0x00FF_AAFF, 4.0),
        (Field::Thickness, "250", 0x00FF_AAFF, 25.0),
    ] {
        click(&mut editor, Button::Field(field));
        assert!(editor.is_typing());
        for symbol in text.chars() {
            editor.press_key(Key::Insert(symbol.to_string()));
        }
        assert_eq!(editor.press_key(Key::Enter), None);
        assert!(!editor.is_typing());
        let pen = editor.shapes[0].pen();
        assert_eq!((pen.color, pen.thickness), (Color(color), thickness));
    }
    assert_eq!(
        editor.recent_colors,
        [Color(0x00FF_AAFF), Color(0x0000_AAFF)]
    );
    editor.press_key(Key::Undo);
    assert_eq!(editor.shapes[0].pen().thickness, 4.0);
    editor.press_key(Key::Undo);
    assert_eq!(editor.shapes[0].pen().color, Color(0x0000_AAFF));
}

#[test]
fn unknown_symbol_does_not_empty_the_field() {
    let mut editor = selected();
    click(&mut editor, Button::Palette);
    click(&mut editor, Button::Field(Field::Thickness));
    editor.press_key(Key::Insert("ж".to_owned()));
    let entry = editor.entry.as_ref().unwrap();
    assert_eq!(
        (entry.input.text.as_str(), entry.is_whole_selected),
        ("4", true)
    );
}

#[test]
fn text_closed_without_changes_is_not_a_step_back() {
    let mut editor = written();
    editor.press_twice(area_of_first(&editor).center(), None);
    editor.release();
    editor.press_key(Key::Escape);
    editor.press_key(Key::Undo);
    assert!(editor.shapes.is_empty());
}

#[test]
fn undo_in_a_field_keeps_the_open_text() {
    let mut editor = selected();
    click(&mut editor, Button::Tool(Tool::Text));
    drag(&mut editor, (150.0, 150.0), (150.0, 150.0));
    editor.press_key(Key::Insert("a".to_owned()));
    click(&mut editor, Button::Palette);
    click(&mut editor, Button::Field(Field::Hex));
    editor.press_key(Key::Undo);
    assert!(editor.entry.is_none());
    assert_eq!(editor.typing.unwrap().input.text, "a");
}

#[test]
fn shades_and_hue_give_any_color() {
    let mut editor = selected();
    click(&mut editor, Button::Palette);
    let panels = editor.panels(&WIDTHS).unwrap();
    let shades = panels.area_of(Button::Shades).unwrap();
    let hue = panels.area_of(Button::Hue).unwrap();
    let blue = (hue.left + hue.width() * 2.0 / 3.0, hue.top + 1.0);
    drag(&mut editor, blue, blue);
    let brightest = (shades.right + 90.0, shades.top - 90.0);
    drag(
        &mut editor,
        (shades.left + 5.0, shades.center().y),
        brightest,
    );
    assert_eq!(editor.pen.color, Color(0x0000_00FF));
    assert_eq!(editor.recent_colors[0], editor.pen.color);
}

fn written() -> Editor {
    let mut editor = selected();
    click(&mut editor, Button::Tool(Tool::Text));
    drag(&mut editor, (150.0, 150.0), (150.0, 150.0));
    editor.press_key(Key::Insert("Да".to_owned()));
    editor.finish_typing();
    for shape in editor.shapes.iter_mut().chain(&mut editor.kept) {
        if let Shape::Text { size, .. } = shape {
            *size = Point::new(40.0, 20.0);
        }
    }
    editor
}

#[test]
fn written_text_is_opened_by_a_double_click() {
    let mut editor = written();
    let inside = area_of_first(&editor).center();
    assert!(editor.chosen_frame().is_some());
    editor.press_twice(inside, None);
    assert!(editor.chosen_frame().is_none());
    editor.release();
    editor.press_key(Key::Insert("!".to_owned()));
    editor.press_key(Key::Escape);
    assert!(matches!(&editor.shapes[..], [Shape::Text { text, .. }] if text == "Да!"));
    editor.press_key(Key::Undo);
    assert!(matches!(&editor.shapes[..], [Shape::Text { text, .. }] if text == "Да"));
    editor.press_key(Key::Undo);
    assert!(editor.shapes.is_empty());
}

#[test]
fn text_is_opened_by_a_double_click_with_any_tool() {
    for tool in [Tool::Pencil, Tool::Marker, Tool::Number, Tool::Arrow] {
        let mut editor = written();
        let inside = area_of_first(&editor).center();
        let place = (inside.x, inside.y);
        click(&mut editor, Button::Tool(tool));
        drag(&mut editor, place, place);
        editor.press_twice(inside, None);
        assert!(editor.typing.is_some(), "{tool:?}");
        assert_eq!(editor.shapes.len(), 1, "{tool:?}");
    }
}

#[test]
fn older_number_on_a_text_survives_a_double_click() {
    let mut editor = written();
    let inside = area_of_first(&editor).center();
    let place = (inside.x, inside.y);
    click(&mut editor, Button::Tool(Tool::Number));
    drag(&mut editor, place, place);
    drag(&mut editor, place, place);
    editor.press_twice(inside, None);
    assert!(editor.typing.is_none());
    assert_eq!(editor.shapes.len(), 2);
}

#[test]
fn picking_ends_with_the_first_selection() {
    let mut editor = editor(Purpose::Pick);
    let command = drag(&mut editor, (10.0, 10.0), (200.0, 200.0));
    assert_eq!(command, Some(Command::Picked));
}

#[test]
fn corner_and_side_change_the_selection() {
    let mut editor = selected();
    drag(&mut editor, (404.0, 404.0), (500.0, 450.0));
    assert_eq!(
        editor.selection,
        Some(Area::sized(100.0, 100.0, 396.0, 346.0))
    );
    drag(&mut editor, (95.0, 270.0), (150.0, 20.0));
    assert_eq!(
        editor.selection,
        Some(Area::sized(155.0, 100.0, 341.0, 346.0))
    );
}

#[test]
fn editor_starts_with_the_move_tool() {
    let mut editor = selected();
    drag(&mut editor, (200.0, 200.0), (250.0, 230.0));
    assert_eq!(
        editor.selection,
        Some(Area::sized(150.0, 130.0, 300.0, 300.0))
    );
}

#[test]
fn move_tool_keeps_the_selection_on_the_picture() {
    let mut editor = selected();
    click(&mut editor, Button::Tool(Tool::Move));
    drag(&mut editor, (250.0, 250.0), (-900.0, 260.0));
    assert_eq!(
        editor.selection,
        Some(Area::sized(0.0, 110.0, 300.0, 300.0))
    );
}

#[test]
fn moved_selection_keeps_its_size_in_a_zoomed_file() {
    let mut editor = Editor::for_file(Picture::new(1000, 500, Vec::new()), FILE_SCREEN);
    editor.take_tool(Tool::Move);
    editor.view = View {
        scale: 1.2,
        offset: Point::default(),
    };
    drag(&mut editor, (600.0, 300.0), (549.0, 300.0));
    assert_eq!(editor.selection, Some(editor.picture.area()));
}

#[test]
fn small_selection_is_moved_by_its_middle() {
    let mut editor = editor(Purpose::Edit);
    drag(&mut editor, (100.0, 100.0), (118.0, 118.0));
    editor.take_tool(Tool::Move);
    drag(&mut editor, (109.0, 109.0), (119.0, 114.0));
    let moved = Area::sized(110.0, 105.0, 18.0, 18.0);
    assert_eq!(editor.selection, Some(moved));
    drag(&mut editor, (128.0, 114.0), (138.0, 200.0));
    let stretched = Area::sized(110.0, 105.0, 28.0, 18.0);
    assert_eq!(editor.selection, Some(stretched));
}

#[test]
fn pointer_shows_what_a_press_will_do() {
    let mut editor = drawn(Tool::Rectangle, (150.0, 150.0), (250.0, 250.0));
    let panels = editor.panels(&WIDTHS);
    let pointer = |editor: &Editor, x: f32, y: f32| {
        editor.pointer(Point::new(x, y), editor.panels(&WIDTHS).as_ref())
    };
    for (x, y, expected) in [
        (255.0, 255.0, Pointer::DiagonalDown),
        (200.0, 255.0, Pointer::Vertical),
        (200.0, 200.0, Pointer::Move),
        (330.0, 330.0, Pointer::Cross),
        (405.0, 250.0, Pointer::Horizontal),
        (405.0, 95.0, Pointer::DiagonalUp),
    ] {
        assert_eq!(pointer(&editor, x, y), expected, "{x} {y}");
    }
    let close = panels.unwrap().area_of(Button::Close).unwrap().center();
    assert_eq!(pointer(&editor, close.x, close.y), Pointer::Hand);
    editor.press(Point::new(200.0, 200.0), None);
    assert_eq!(pointer(&editor, close.x, close.y), Pointer::Move);
    editor.release();
    editor.take_tool(Tool::Text);
    assert_eq!(pointer(&editor, 200.0, 200.0), Pointer::Text);
}

#[test]
fn keys_and_wheel_do_not_interrupt_a_drag() {
    let mut editor = drawn(Tool::Rectangle, (150.0, 150.0), (250.0, 250.0));
    editor.press(Point::new(200.0, 200.0), None);
    editor.drag_to(Point::new(220.0, 200.0), None);
    for key in [Key::Left, Key::Copy, Key::Save, Key::Print, Key::Undo] {
        assert_eq!(editor.press_key(key), None);
    }
    editor.turn_wheel(3.0, Point::default(), false);
    editor.drag_to(Point::new(221.0, 200.0), None);
    editor.release();
    let moved = Area::sized(171.0, 150.0, 100.0, 100.0);
    assert_eq!(area_of_first(&editor), moved);
    assert_eq!(editor.shapes[0].pen(), editor.pen);
}

#[test]
fn palette_is_closed_together_with_its_selection() {
    let mut editor = selected();
    click(&mut editor, Button::Palette);
    editor.press(Point::new(900.0, 50.0), None);
    assert_eq!(editor.press_key(Key::Escape), Some(Command::Close));
}

#[test]
fn wheel_does_not_disturb_a_moved_picture() {
    let mut editor = Editor::for_file(Picture::new(600, 9000, Vec::new()), FILE_SCREEN);
    let (start, point) = (editor.view.offset, Point::new(500.0, 250.0));
    editor.press_middle(point);
    for is_zooming in [true, false] {
        editor.turn_wheel(-1.0, point, is_zooming);
    }
    editor.drag_to(point.offset(1.0, 0.0), None);
    assert_eq!(editor.view.scale, 1.0);
    assert_eq!(editor.view.offset, start.offset(1.0, 0.0));
}

#[test]
fn unfinished_selection_can_only_be_closed() {
    let mut editor = editor(Purpose::Edit);
    editor.press(Point::new(100.0, 100.0), None);
    for key in [Key::Copy, Key::Save, Key::Print] {
        assert_eq!(editor.press_key(key), None);
    }
    assert_eq!(editor.press_key(Key::Escape), Some(Command::Close));
}

#[test]
fn buttons_do_not_light_up_under_a_drawn_line() {
    let mut editor = selected();
    let panels = editor.panels(&WIDTHS).unwrap();
    let button = Button::Tool(Tool::Blur);
    let place = panels.area_of(button).unwrap().center();
    editor.drag_to(place, Some(&panels));
    assert_eq!(editor.hovered, Some(button));
    editor.press(Point::new(200.0, 200.0), Some(&panels));
    editor.drag_to(place, Some(&panels));
    assert_eq!(editor.hovered, None);
}

#[test]
fn drawing_and_undo_change_the_shapes() {
    let mut editor = selected();
    for tool in [Tool::Arrow, Tool::Marker, Tool::Number, Tool::Number] {
        click(&mut editor, Button::Tool(tool));
        drag(&mut editor, (150.0, 150.0), (200.0, 220.0));
    }
    assert_eq!(editor.shapes.len(), 4);
    assert!(matches!(editor.shapes[3], Shape::Number { value: 2, .. }));
    editor.press_key(Key::Undo);
    click(&mut editor, Button::Undo);
    assert_eq!(editor.shapes.len(), 2);
}

#[test]
fn new_selection_starts_outside_only_without_shapes() {
    let mut editor = selected();
    editor.take_tool(Tool::Arrow);
    drag(&mut editor, (900.0, 50.0), (1000.0, 90.0));
    assert_eq!(
        editor.selection,
        Some(Area::sized(900.0, 50.0, 100.0, 40.0))
    );
    drag(&mut editor, (910.0, 60.0), (950.0, 80.0));
    let selection = editor.selection;
    drag(&mut editor, (300.0, 300.0), (350.0, 350.0));
    assert_eq!(editor.selection, selection);
    assert_eq!(editor.shapes.len(), 2);
}

#[test]
fn number_stands_only_on_the_selection() {
    let mut editor = selected();
    click(&mut editor, Button::Tool(Tool::Number));
    for x in [150.0, 700.0, 200.0] {
        drag(&mut editor, (x, 150.0), (x, 150.0));
    }
    assert_eq!(editor.shapes.len(), 2);
    assert!(matches!(editor.shapes[1], Shape::Number { value: 2, .. }));
}

#[test]
fn text_is_edited_with_russian_letters() {
    let mut editor = selected();
    click(&mut editor, Button::Tool(Tool::Text));
    drag(&mut editor, (150.0, 150.0), (150.0, 150.0));
    for key in [
        Key::Insert("Приветт".to_owned()),
        Key::Backspace,
        Key::Home,
        Key::Backspace,
        Key::Right,
        Key::Delete,
        Key::End,
        Key::Enter,
        Key::Insert("я".to_owned()),
    ] {
        assert_eq!(editor.press_key(key), None);
    }
    assert_eq!(editor.press_key(Key::Escape), None);
    let [Shape::Text { text, .. }] = &editor.shapes[..] else {
        panic!("{:?}", editor.shapes);
    };
    assert_eq!(text, "Пивет\nя");
    assert_eq!(editor.press_key(Key::Escape), Some(Command::Close));
}

#[test]
fn unfinished_text_gets_into_the_copy() {
    let mut editor = selected();
    editor.take_tool(Tool::Text);
    drag(&mut editor, (150.0, 150.0), (150.0, 150.0));
    editor.press_key(Key::Insert("a".to_owned()));
    assert_eq!(editor.press_key(Key::Copy), Some(Command::Copy));
    assert_eq!(editor.shapes.len(), 1);
}

#[test]
fn format_menu_saves_and_remembers() {
    let mut editor = selected();
    assert_eq!(click(&mut editor, Button::Formats), None);
    let command = click(&mut editor, Button::Format(Format::Jpg));
    assert_eq!(command, Some(Command::Save(Format::Jpg)));
    assert!(!editor.is_menu_open);
    for is_open in [true, false] {
        click(&mut editor, Button::Formats);
        assert_eq!(editor.is_menu_open, is_open);
    }
    let command = editor.press_key(Key::Save);
    assert_eq!(command, Some(Command::Save(Format::Jpg)));
}

#[test]
fn wheel_and_slider_change_the_thickness() {
    let mut editor = selected();
    editor.turn_wheel(3.0, Point::default(), false);
    assert_eq!(editor.pen.thickness, 7.0);
    for _ in 0..4 {
        editor.turn_wheel(0.25, Point::default(), false);
    }
    assert_eq!(editor.pen.thickness, 8.0);
    editor.turn_wheel(-30.0, Point::default(), false);
    assert_eq!(editor.pen.thickness, Pen::THINNEST);
    click(&mut editor, Button::Palette);
    let slider = editor
        .panels(&WIDTHS)
        .unwrap()
        .area_of(Button::Thickness)
        .unwrap();
    let start = (slider.left + 1.0, slider.center().y);
    drag(&mut editor, start, (5000.0, 0.0));
    assert_eq!(editor.pen.thickness, Pen::THICKEST);
    click(&mut editor, Button::Field(Field::Thickness));
    editor.turn_wheel(-1.0, Point::default(), false);
    assert!(editor.entry.is_none());
}

#[test]
fn wheel_changes_nothing_while_the_size_is_hidden() {
    let mut editor = editor(Purpose::Edit);
    let before = editor.pen;
    editor.turn_wheel(3.0, Point::default(), false);
    editor.press(Point::new(100.0, 100.0), None);
    editor.turn_wheel(3.0, Point::default(), false);
    assert_eq!(editor.pen, before);
}

#[test]
fn panels_stand_on_the_screen_with_the_selection() {
    let mut editor = editor(Purpose::Edit);
    drag(&mut editor, (700.0, 100.0), (1000.0, 300.0));
    assert_eq!(editor.screen().area.left, 800.0);
}

#[test]
fn big_file_fits_and_a_long_one_scrolls() {
    let wide = Editor::for_file(Picture::new(4000, 1000, Vec::new()), FILE_SCREEN);
    let shown = wide.selection_on_screen().unwrap();
    assert!(shown.left >= 0.0 && shown.right <= 1000.0, "{shown:?}");

    let mut long = Editor::for_file(Picture::new(600, 9000, Vec::new()), FILE_SCREEN);
    assert_eq!(long.view.scale, 1.0);
    let top = long.view.offset.y;
    long.turn_wheel(1.0, Point::default(), false);
    assert_eq!(long.view.offset.y, top);
    long.turn_wheel(-1000.0, Point::default(), false);
    let shown = long.view.to_screen(&long.picture.area());
    assert!(shown.bottom < 800.0 && shown.bottom > 600.0, "{shown:?}");
}

#[test]
fn zoom_keeps_the_point_under_the_cursor() {
    let mut editor = Editor::for_file(Picture::new(500, 500, Vec::new()), FILE_SCREEN);
    let point = Point::new(430.0, 310.0);
    let before = editor.view.to_picture(point);
    editor.turn_wheel(2.0, point, true);
    assert!(editor.view.to_picture(point).distance(before) < 1.0);
    assert!(editor.view.scale > 1.0);
}

#[test]
fn opened_picture_always_stands_on_whole_pixels() {
    let screen = Screen {
        area: Area::sized(0.0, 0.0, 1920.0, 1080.0),
        scale: 1.25,
    };
    let mut editor = Editor::for_file(Picture::new(1201, 5000, Vec::new()), screen);
    for (steps, is_zooming) in [(-1000.0, false), (1.0, true), (-1.0, true)] {
        editor.turn_wheel(steps, Point::new(803.0, 331.0), is_zooming);
        let offset = editor.view.offset;
        assert_eq!(offset, offset.rounded(), "{steps} {is_zooming}");
    }
}
