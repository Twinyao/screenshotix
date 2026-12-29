use super::*;
use crate::recording::panel::sheet::Font;
use crate::recording::panel::tests::{monitors, ruler, status};
use crate::recording::timeline::SECOND;
use crate::settings::video::{Codec, Countdown, Maker, Rate, Size};

const NOW: Moment = Moment(100 * SECOND);
const NVIDIA: Compression = Compression {
    codec: Codec::H264,
    maker: Maker::Nvidia,
};
const PROCESSOR: Compression = Compression {
    codec: Codec::H264,
    maker: Maker::Processor,
};
const MIDDLE: Point = Point::new(1280.0, 600.0);
const LAST: Bounds = Bounds::sized(100, 200, 800, 600);

struct Rig {
    board: Board,
    scene: Scene,
    now: Moment,
}

impl Rig {
    fn new(subject: Subject) -> Self {
        Self::with(subject, Video::default(), MIDDLE)
    }

    fn with(subject: Subject, video: Video, cursor: Point) -> Self {
        let offered = vec![NVIDIA, PROCESSOR];
        let board = Board::new(subject, video, offered, monitors().into(), cursor);
        let mut rig = Self {
            board,
            scene: Scene::default(),
            now: NOW,
        };
        rig.look();
        rig
    }

    fn recording(subject: Subject) -> Self {
        let mut rig = Self::new(subject);
        if subject == Subject::Window {
            rig.board.see(windows());
            rig.look();
            rig.press(Point::new(700.0, 500.0));
        }
        rig.click(Button::Record);
        rig.show(Stage::Running(State::Recording));
        rig.orders();
        rig
    }

    fn look(&mut self) {
        self.scene = self.board.settled_scene(&ruler, self.now);
    }

    fn wait_out_a_double_click(&mut self) {
        self.now.0 += win::double_click_time().as_millis() as i64 * MILLISECOND;
    }

    fn orders(&mut self) -> Vec<Order> {
        mem::take(&mut self.board.orders)
    }

    fn show(&mut self, stage: Stage) {
        self.board.take(status(stage));
        self.look();
    }

    fn warn(&mut self, stage: Stage, warning: Warning) {
        self.board.take(Status {
            warning: Some(warning),
            ..status(stage)
        });
        self.look();
    }

    fn move_to(&mut self, point: Point) {
        self.board.move_to(point, &self.scene);
        self.look();
    }

    fn drag(&mut self, from: Point, to: Point) {
        self.board.press(from, &self.scene, self.now);
        self.look();
        self.move_to(to);
        self.board.release();
        self.look();
    }

    fn press(&mut self, point: Point) {
        self.drag(point, point);
    }

    fn escape(&mut self) {
        self.board.escape();
        self.look();
    }

    fn place(&self, button: Button) -> Option<Area> {
        self.scene.find(button).map(|(_, area)| area)
    }

    fn click(&mut self, button: Button) {
        let place = self.place(button);
        self.press(place.unwrap_or_else(|| panic!("{button:?}")).center());
    }

    fn sheet(&self, kind: Kind) -> Option<&Placed> {
        self.scene.sheets.iter().find(|placed| placed.kind == kind)
    }

    fn film(&self) -> Area {
        self.sheet(Kind::Film).unwrap().place
    }

    fn has(&self, kind: Kind) -> bool {
        self.sheet(kind).is_some()
    }
}

fn windows() -> Vec<Candidate> {
    [
        (1, "Кошка", Area::sized(600.0, 300.0, 400.0, 400.0)),
        (2, "Собака", Area::sized(500.0, 200.0, 1000.0, 700.0)),
        (3, "Кролик", Area::sized(3000.0, 200.0, 1200.0, 800.0)),
    ]
    .map(|(handle, title, area)| Candidate {
        handle,
        title: title.to_owned(),
        area,
    })
    .into()
}

fn with_last_region(bounds: Bounds) -> Video {
    Video {
        last_region: Some(Region(bounds)),
        ..Video::default()
    }
}

fn started(orders: &[Order]) -> Option<&Target> {
    orders.iter().find_map(|order| match order {
        Order::Start { target, .. } => Some(target),
        _ => None,
    })
}

#[test]
fn region_is_recorded_as_it_was_drawn() {
    let mut rig = Rig::new(Subject::Region);
    rig.drag(Point::new(200.0, 100.0), Point::new(500.0, 300.0));
    assert_eq!(rig.board.region, Area::sized(200.0, 100.0, 300.0, 200.0));
    rig.drag(Point::new(500.0, 200.0), Point::new(601.0, 900.0));
    assert_eq!(rig.board.region, Area::sized(200.0, 100.0, 400.0, 200.0));
    rig.drag(Point::new(400.0, 150.0), Point::new(450.0, 190.0));
    let bounds = Bounds::sized(250, 140, 400, 200);
    assert_eq!(region::bounds(&rig.board.region), bounds);
    assert_eq!(rig.orders(), []);

    rig.click(Button::Record);
    let mut video = Video::default();
    let last = Choice::LastRegion(Region(bounds));
    last.apply_to(&mut video);
    let start = Order::Start {
        target: Target::Region(bounds),
        video: Box::new(video),
    };
    assert_eq!(rig.orders(), [Order::Change(last), start]);
}

#[test]
fn trembling_hand_does_not_change_the_region() {
    let mut rig = Rig::new(Subject::Region);
    let before = rig.board.region;
    let corner = Point::new(before.left, before.top);
    for place in [corner, before.center(), Point::new(30.0, 30.0)] {
        rig.drag(place, place.offset(2.0, 2.0));
        assert_eq!(rig.board.region, before);
    }
}

#[test]
fn region_reaches_over_two_screens() {
    let mut rig = Rig::new(Subject::Region);
    rig.drag(Point::new(2400.0, 100.0), Point::new(2900.0, 500.0));
    assert_eq!(rig.board.region, Area::sized(2400.0, 100.0, 500.0, 400.0));
    rig.click(Button::Record);
    let bounds = Bounds::sized(2400, 100, 500, 400);
    assert_eq!(started(&rig.orders()), Some(&Target::Region(bounds)));
}

#[test]
fn chosen_ratio_is_kept_until_an_exact_size() {
    let mut rig = Rig::new(Subject::Region);
    rig.click(Button::Open(List::Ratio));
    rig.click(Button::Ratio(Some(Ratio::ALL[2])));
    let square = rig.board.region;
    assert_eq!(square.width(), square.height());
    assert!(rig.has(Kind::List));
    rig.press(Point::new(20.0, 20.0));
    assert!(!rig.has(Kind::List));

    let corner = Point::new(square.right, square.bottom);
    rig.drag(corner, corner.offset(-300.0, -100.0));
    let smaller = rig.board.region;
    assert_eq!(smaller.width(), square.width() - 300.0);
    assert_eq!(smaller.width(), smaller.height());

    rig.click(Button::Open(List::Ratio));
    rig.click(Button::Exact(region::EXACT_SIZES[2]));
    let region = rig.board.region;
    assert_eq!((region.width(), region.height()), (854.0, 480.0));
    assert_eq!(rig.board.ratio, None);
}

#[test]
fn same_region_starts_at_once_when_it_is_still_on_a_screen() {
    let mut rig = Rig::with(Subject::Same, with_last_region(LAST), MIDDLE);
    assert_eq!(started(&rig.orders()), Some(&Target::Region(LAST)));
    assert_eq!(rig.scene.sheets, []);

    let gone = Bounds::sized(-1900, 200, 800, 600);
    for video in [Video::default(), with_last_region(gone)] {
        let mut rig = Rig::with(Subject::Same, video, MIDDLE);
        assert_eq!(rig.orders(), []);
        assert_eq!(rig.board.region, region::usual(&monitors()[0].area));
        assert!(rig.place(Button::Record).is_some());
    }
}

#[test]
fn window_under_the_cursor_is_lit_and_taken_by_a_click() {
    let mut rig = Rig::new(Subject::Window);
    rig.board.see(windows());
    rig.look();
    assert_eq!(rig.place(Button::Record), None);

    rig.move_to(Point::new(700.0, 500.0));
    let [upper, lower, _] = windows().try_into().unwrap();
    let veil = rig.scene.veil.clone().unwrap();
    assert_eq!(
        (veil.lit, veil.outline),
        (Some(upper.area), Some(upper.area))
    );
    rig.move_to(Point::new(1200.0, 500.0));
    let veil = rig.scene.veil.clone().unwrap();
    assert_eq!(veil.outline, Some(lower.area));

    rig.press(Point::new(700.0, 500.0));
    assert_eq!(rig.scene.veil.as_ref().unwrap().outline, None);
    rig.click(Button::Record);
    assert_eq!(started(&rig.orders()), Some(&Target::Window(1)));
}

#[test]
fn window_that_closes_is_not_chosen_any_more() {
    let mut rig = Rig::new(Subject::Window);
    rig.board.see(windows());
    rig.look();
    rig.press(Point::new(700.0, 500.0));
    assert!(rig.place(Button::Record).is_some());
    rig.board.see(windows().split_off(1));
    rig.look();
    assert_eq!(rig.place(Button::Record), None);
}

#[test]
fn panel_shields_the_windows_below_it() {
    let mut rig = Rig::new(Subject::Window);
    let everywhere = Candidate {
        handle: 9,
        title: String::new(),
        area: monitors()[0].area,
    };
    rig.board.see(vec![everywhere]);
    rig.look();
    let film = rig.film();
    rig.press(Point::new(film.left + 5.0, film.center().y));
    assert_eq!(rig.board.window, None);
    assert_eq!(rig.scene.veil.as_ref().unwrap().lit, None);
}

#[test]
fn whole_screen_is_the_one_under_the_cursor() {
    let [main, side] = monitors();
    let subject = Subject::Screen;
    let mut rig = Rig::with(subject, Video::default(), Point::new(3000.0, 700.0));
    assert_eq!(rig.scene.veil.as_ref().unwrap().lit, Some(side.area));
    rig.press(Point::new(500.0, 500.0));
    assert_eq!(rig.scene.veil.as_ref().unwrap().lit, Some(main.area));
    rig.click(Button::Record);
    assert_eq!(started(&rig.orders()), Some(&Target::Screen(main.name)));
}

#[test]
fn whole_screen_from_the_list_is_the_screen_with_the_list() {
    let mut rig = Rig::new(Subject::Region);
    rig.drag(Point::new(3000.0, 200.0), Point::new(4000.0, 700.0));
    rig.click(Button::Open(List::Target));
    rig.click(Button::Aim(Aim::Screen));
    let [_, side] = monitors();
    assert_eq!(rig.scene.veil.as_ref().unwrap().lit, Some(side.area));
    assert!(!rig.has(Kind::List));
}

#[test]
fn panel_stays_on_the_screen_where_the_window_was_asked_for() {
    let [_, side] = monitors();
    let mut rig = Rig::new(Subject::Region);
    rig.drag(Point::new(3000.0, 200.0), Point::new(4000.0, 700.0));
    rig.click(Button::Open(List::Target));
    rig.click(Button::Aim(Aim::Window));
    assert_eq!(rig.film().cut_to(&side.area), rig.film());
    rig.board.see(windows());
    rig.look();
    assert_eq!(rig.film().cut_to(&side.area), rig.film());
}

#[test]
fn panel_stays_on_the_screen_of_a_chosen_window_that_closes() {
    let [_, side] = monitors();
    let mut rig = Rig::new(Subject::Window);
    rig.board.see(windows());
    rig.look();
    rig.press(Point::new(3500.0, 500.0));
    assert_eq!(rig.film().cut_to(&side.area), rig.film());
    rig.board.see(Vec::new());
    rig.look();
    assert_eq!(rig.place(Button::Record), None);
    assert_eq!(rig.film().cut_to(&side.area), rig.film());
}

#[test]
fn small_region_over_the_border_of_two_screens_is_never_lost() {
    let across = Area::sized(2410.0, 100.0, 300.0, 300.0);
    let mut rig = Rig::new(Subject::Region);
    rig.drag(Point::new(2410.0, 100.0), Point::new(2710.0, 400.0));
    assert_eq!(rig.board.region, across);
    rig.warn(Stage::Choosing, Warning::NotStored);
    assert_eq!(rig.board.region, across);
    rig.click(Button::Record);
    rig.show(Stage::Running(State::Counting { zero: NOW }));
    rig.escape();
    rig.show(Stage::Choosing);
    assert_eq!(rig.board.region, across);

    let bounds = region::bounds(&across);
    let mut rig = Rig::with(Subject::Same, with_last_region(bounds), MIDDLE);
    assert_eq!(started(&rig.orders()), Some(&Target::Region(bounds)));
}

#[test]
fn question_goes_with_the_recording_it_belongs_to() {
    for state in [State::Finishing, State::Done, State::Failed] {
        let mut rig = Rig::recording(Subject::Region);
        rig.click(Button::Ask);
        rig.show(Stage::Running(state));
        assert_eq!(rig.scene, Scene::default());
        assert!(!rig.board.is_escape_wanted());
    }
}

#[test]
fn late_status_does_not_bring_the_choice_back() {
    let warning = Warning::NotStored;
    let mut rig = Rig::new(Subject::Region);
    rig.click(Button::Record);
    rig.warn(Stage::Choosing, warning);
    assert_eq!(rig.scene.sheets, []);
    rig.show(Stage::Running(State::Counting { zero: NOW }));
    rig.warn(Stage::Choosing, warning);
    assert!(rig.place(Button::Record).is_some());
}

#[test]
fn region_is_replaced_only_after_a_change_of_the_screens() {
    let [mut main, mut low] = monitors();
    main.area = Area::sized(0.0, 0.0, 1000.0, 1000.0);
    low.area = Area::sized(1000.0, 0.0, 1000.0, 300.0);
    let subject = Subject::Region;
    let monitors = vec![main.clone(), low];
    let mut board = Board::new(subject, Video::default(), Vec::new(), monitors, MIDDLE);
    let scene = board.settled_scene(&ruler, NOW);
    board.press(Point::new(990.0, 900.0), &scene, NOW);
    board.move_to(Point::new(999.0, 990.0), &scene);
    board.release();
    let drawn = Area::sized(990.0, 840.0, 160.0, 160.0);
    assert_eq!(board.region, drawn);
    board.take(status(Stage::Choosing));
    assert_eq!(board.region, drawn);
    board.rearrange(vec![main.clone()]);
    assert_eq!(board.region, region::usual(&main.area));
}

#[test]
fn start_from_outside_records_what_is_chosen_on_the_panel() {
    let mut rig = Rig::new(Subject::Window);
    rig.board.start();
    assert_eq!(rig.orders(), []);
    rig.board.see(windows());
    rig.look();
    rig.press(Point::new(700.0, 500.0));
    rig.board.start();
    rig.board.start();
    let orders = rig.orders();
    assert_eq!(orders.len(), 1);
    assert_eq!(started(&orders), Some(&Target::Window(1)));
    rig.show(Stage::Running(State::Recording));
    rig.board.start();
    assert_eq!(rig.orders(), []);
}

#[test]
fn escape_right_after_the_start_gives_the_choice_back() {
    let mut rig = Rig::new(Subject::Region);
    rig.click(Button::Record);
    rig.orders();
    rig.escape();
    assert_eq!(rig.orders(), [Order::CancelCountdown]);
    rig.show(Stage::Choosing);
    rig.drag(Point::new(100.0, 100.0), Point::new(900.0, 700.0));
    assert_eq!(rig.film().top, 716.0);
}

#[test]
fn film_is_moved_by_hand_until_the_target_changes() {
    let mut rig = Rig::new(Subject::Region);
    let usual = rig.film();
    let grabbed = Point::new(usual.left + 6.0, usual.top + 30.0);
    rig.click(Button::Open(List::More));
    rig.drag(grabbed, grabbed.offset(-300.0, -500.0));
    assert_eq!(rig.film(), usual.moved(Point::new(-300.0, -500.0)));
    assert!(!rig.has(Kind::List));

    rig.click(Button::Record);
    rig.show(Stage::Running(State::Recording));
    assert_eq!(rig.film().left, usual.left - 300.0);
    rig.show(Stage::Choosing);
    rig.drag(Point::new(100.0, 100.0), Point::new(900.0, 700.0));
    assert_eq!(rig.film().top, 716.0);
}

#[test]
fn film_takes_the_scale_of_the_screen_it_is_moved_to() {
    let mut rig = Rig::recording(Subject::Region);
    let film = rig.film();
    let grabbed = Point::new(film.left + 10.0, film.top + 30.0);
    let place = Point::new(3500.0, 900.0);
    rig.drag(grabbed, place);
    let moved = rig.sheet(Kind::Film).unwrap();
    assert_eq!(moved.scale, 1.5);
    let corner = Point::new(moved.place.left, moved.place.top);
    assert_eq!(corner, place.offset(-15.0, -45.0));
    let beyond = Point::new(9000.0, 9000.0);
    rig.drag(corner.offset(15.0, 45.0), beyond);
    let [_, side] = monitors();
    assert_eq!(rig.film().cut_to(&side.area), rig.film());
}

#[test]
fn choices_are_told_and_the_list_stays_open() {
    let mut rig = Rig::new(Subject::Region);
    rig.click(Button::Open(List::Quality));
    rig.click(Button::Size(Size::Lines720));
    rig.click(Button::Rate(Rate::Fps60));
    rig.click(Button::Compression(PROCESSOR));
    rig.click(Button::Open(List::More));
    rig.click(Button::Countdown(Countdown::None));
    rig.click(Button::Cursor);
    rig.click(Button::Cursor);
    assert!(rig.has(Kind::List));
    let changes = [
        Choice::Size(Size::Lines720),
        Choice::Rate(Rate::Fps60),
        Choice::Compression(PROCESSOR),
        Choice::Countdown(Countdown::None),
        Choice::Cursor(false),
        Choice::Cursor(true),
    ];
    assert_eq!(rig.orders(), changes.map(Order::Change));
    assert_eq!(lists::short(&rig.board.encoding()), "720p, 60");
}

#[test]
fn own_bitrate_begins_with_the_present_one_and_is_told_once() {
    let mut rig = Rig::new(Subject::Region);
    rig.click(Button::Open(List::Quality));
    rig.click(Button::Quality(Quality::High));
    rig.orders();
    rig.click(Button::Quality(Quality::Own));
    let begun = [Choice::Bitrate(8), Choice::Quality(Quality::Own)];
    assert_eq!(rig.orders(), begun.map(Order::Change));

    let slider = rig.place(Button::Bitrate).unwrap();
    let middle = slider.center();
    rig.board.press(middle, &rig.scene, NOW);
    rig.look();
    rig.move_to(middle.offset(20.0, 300.0));
    rig.move_to(Point::new(2559.0, middle.y));
    assert_eq!(rig.orders(), []);
    rig.board.release();
    let highest = Choice::Bitrate(Video::HIGHEST_BITRATE);
    assert_eq!(rig.orders(), [Order::Change(highest)]);

    rig.board.press(middle, &rig.scene, NOW);
    rig.escape();
    assert!(matches!(
        rig.orders()[..],
        [Order::Change(Choice::Bitrate(75 | 76))]
    ));
}

#[test]
fn escape_closes_the_list_and_then_the_panel() {
    let mut rig = Rig::new(Subject::Region);
    rig.click(Button::Open(List::Target));
    assert!(rig.board.is_escape_wanted());
    rig.escape();
    assert!(!rig.has(Kind::List));
    assert_eq!(rig.orders(), []);
    rig.escape();
    assert_eq!(rig.orders(), [Order::Close]);
}

#[test]
fn click_beside_an_open_list_only_closes_it() {
    let mut rig = Rig::new(Subject::Region);
    let region = rig.board.region;
    rig.click(Button::Open(List::More));
    rig.drag(Point::new(50.0, 50.0), Point::new(600.0, 500.0));
    assert!(!rig.has(Kind::List));
    assert_eq!(rig.board.region, region);
    rig.click(Button::Open(List::More));
    rig.click(Button::Open(List::More));
    assert!(!rig.has(Kind::List));
}

#[test]
fn escape_right_after_the_start_mends_a_region_on_a_lost_screen() {
    let [main, _] = monitors();
    let mut rig = Rig::new(Subject::Region);
    rig.drag(Point::new(3000.0, 200.0), Point::new(4000.0, 700.0));
    rig.click(Button::Record);
    let region = rig.board.region;
    rig.board.rearrange(vec![main.clone()]);
    assert_eq!(rig.board.region, region);
    rig.escape();
    assert_eq!(rig.board.region, region::usual(&main.area));
}

#[test]
fn double_click_on_a_button_does_not_skip_the_countdown() {
    let counting = Stage::Running(State::Counting {
        zero: Moment(NOW.0 + 3 * SECOND),
    });
    let mut rig = Rig::new(Subject::Screen);
    let button = rig.place(Button::Record).unwrap().center();
    rig.press(button);
    rig.show(counting);
    rig.orders();
    rig.press(button);
    assert_eq!(rig.orders(), []);
    rig.wait_out_a_double_click();
    rig.press(button);
    assert_eq!(rig.orders(), [Order::SkipCountdown]);
}

#[test]
fn countdown_is_skipped_by_a_click_and_cancelled_by_escape() {
    let counting = Stage::Running(State::Counting {
        zero: Moment(NOW.0 + 5 * SECOND / 2),
    });
    let mut rig = Rig::new(Subject::Region);
    rig.click(Button::Record);
    rig.orders();
    assert_eq!(rig.scene.veil.as_ref().unwrap().leader, None);
    rig.show(counting);
    let leader = rig.scene.veil.as_ref().unwrap().leader.unwrap();
    assert_eq!((leader.seconds, leader.turn), (3, 0.5));
    assert_eq!(rig.scene.sheets, []);

    rig.wait_out_a_double_click();
    rig.press(Point::new(10.0, 10.0));
    assert_eq!(rig.orders(), []);
    rig.press(rig.board.region.center());
    assert_eq!(rig.orders(), [Order::SkipCountdown]);
    rig.escape();
    assert_eq!(rig.orders(), [Order::CancelCountdown]);
    rig.show(Stage::Choosing);
    assert!(rig.place(Button::Record).is_some());
}

#[test]
fn recording_is_paused_resumed_and_stopped() {
    let mut rig = Rig::recording(Subject::Region);
    assert_eq!(rig.scene.veil, None);
    assert!(rig.scene.corners.is_some());
    assert!(!rig.board.is_escape_wanted());
    rig.escape();
    assert_eq!(rig.orders(), []);

    rig.click(Button::Pause);
    rig.show(Stage::Running(State::Paused));
    rig.click(Button::Pause);
    assert_eq!(rig.orders(), [Order::Pause, Order::Resume]);
    rig.click(Button::Stop);
    assert_eq!(rig.orders(), [Order::Stop]);
    assert_eq!(rig.scene, Scene::default());
    rig.show(Stage::Running(State::Finishing));
    assert_eq!(rig.scene, Scene::default());
    rig.show(Stage::Saving);
    let [film] = &rig.scene.sheets[..] else {
        panic!("{:?}", rig.scene);
    };
    assert_eq!((film.kind, film.sheet.buttons.len()), (Kind::Film, 0));
    assert!(rig.scene.corners.is_none());
}

#[test]
fn nothing_is_deleted_without_an_answer() {
    let mut rig = Rig::recording(Subject::Region);
    rig.click(Button::Ask);
    assert!(rig.has(Kind::Question));
    assert!(rig.board.is_escape_wanted());
    rig.escape();
    assert!(!rig.has(Kind::Question));
    rig.click(Button::Ask);
    rig.click(Button::Keep);
    assert!(!rig.has(Kind::Question));
    assert_eq!(rig.orders(), []);

    rig.click(Button::Ask);
    rig.click(Button::StartAgain);
    assert_eq!(rig.orders(), [Order::StartAgain]);
    assert!(!rig.has(Kind::Question));
    rig.click(Button::Ask);
    rig.click(Button::Delete);
    assert_eq!(rig.orders(), [Order::Delete]);
    assert_eq!(rig.scene, Scene::default());
}

#[test]
fn warning_stays_until_it_is_understood_or_changes() {
    let recording = Stage::Running(State::Recording);
    let mut rig = Rig::recording(Subject::Region);
    rig.warn(recording, Warning::NextFile);
    let (warning, film) = (rig.sheet(Kind::Warning).unwrap().place, rig.film());
    assert_eq!(warning.top, film.bottom + 6.0);
    rig.click(Button::Dismiss);
    assert!(!rig.has(Kind::Warning));
    rig.warn(recording, Warning::NextFile);
    assert!(!rig.has(Kind::Warning));
    rig.warn(recording, Warning::FileLost);
    assert!(rig.has(Kind::Warning));
}

#[test]
fn little_space_is_counted_for_the_chosen_area_and_then_measured() {
    let mut rig = Rig::new(Subject::Region);
    rig.drag(Point::new(100.0, 100.0), Point::new(500.0, 400.0));
    let speed = rig.board.encoding().bytes_per_second();
    let room = speed * 60 * LITTLE_MINUTES;
    let is_warned = |rig: &mut Rig, status: Status| {
        rig.board.take(status);
        rig.look();
        assert_eq!(rig.place(Button::Dismiss), None);
        rig.has(Kind::Warning)
    };
    let choosing = |room| Status {
        room,
        ..status(Stage::Choosing)
    };
    assert!(!is_warned(&mut rig, choosing(room)));
    assert!(is_warned(&mut rig, choosing(room - 1)));
    assert!(is_warned(&mut Rig::new(Subject::Screen), choosing(room)));
    let recording = |seconds, bytes| Status {
        time: MediaTime(seconds * SECOND),
        bytes,
        room,
        ..status(Stage::Running(State::Recording))
    };
    rig.click(Button::Record);
    let measured = MEASURED_AFTER as u64 * speed;
    assert!(!is_warned(
        &mut rig,
        recording(MEASURED_AFTER - 1, measured * 2)
    ));
    assert!(is_warned(&mut rig, recording(MEASURED_AFTER, measured * 2)));
    assert!(!is_warned(&mut rig, recording(MEASURED_AFTER, measured)));
}

#[test]
fn warning_on_a_whole_screen_leaves_the_film_the_hint_and_the_question_free() {
    let mut rig = Rig::recording(Subject::Screen);
    rig.warn(Stage::Running(State::Recording), Warning::NextFile);
    let film = rig.film();
    let warning = rig.sheet(Kind::Warning).unwrap().place;
    assert_eq!(warning.bottom, film.top - 6.0);
    rig.move_to(rig.place(Button::Pause).unwrap().center());
    let hint = rig.sheet(Kind::Hint).unwrap().place;
    assert!(!hint.overlaps(&warning) && !hint.overlaps(&film));
    rig.click(Button::Ask);
    let question = rig.sheet(Kind::Question).unwrap().place;
    assert!(!question.overlaps(&warning) && !question.overlaps(&film));
}

#[test]
fn hint_follows_the_cursor_and_leaves_with_it() {
    let mut rig = Rig::recording(Subject::Region);
    let pause = rig.place(Button::Pause).unwrap().center();
    rig.move_to(pause);
    assert!(rig.has(Kind::Hint));
    assert_eq!(rig.board.pointer(&rig.scene), Pointer::Hand);
    let hint = rig.sheet(Kind::Hint).unwrap().place;
    assert!(hint.bottom < rig.film().top);
    rig.board.leave();
    rig.look();
    assert!(!rig.has(Kind::Hint));
    assert_eq!(rig.board.pointer(&rig.scene), Pointer::Arrow);
}

#[test]
fn pointer_tells_what_a_press_will_do() {
    let mut rig = Rig::new(Subject::Region);
    let region = rig.board.region;
    for (place, expected) in [
        (Point::new(region.left, region.top), Pointer::DiagonalDown),
        (Point::new(region.right, region.top), Pointer::DiagonalUp),
        (
            Point::new(region.right, region.center().y),
            Pointer::Horizontal,
        ),
        (region.center(), Pointer::Move),
        (Point::new(40.0, 40.0), Pointer::Cross),
        (rig.place(Button::Record).unwrap().center(), Pointer::Hand),
    ] {
        rig.move_to(place);
        assert_eq!(rig.board.pointer(&rig.scene), expected, "{place:?}");
    }
}

#[test]
fn frame_follows_the_window_while_the_film_stays() {
    let mut rig = Rig::recording(Subject::Window);
    assert_eq!(rig.board.followed_window(), Some(1));
    let (film, corners) = (rig.film(), rig.scene.corners.unwrap());
    let moved = Area::sized(900.0, 100.0, 400.0, 400.0);
    rig.board.follow(Some(moved));
    rig.look();
    assert_eq!(rig.film(), film);
    assert_ne!(rig.scene.corners, Some(corners));
    rig.board.follow(None);
    rig.look();
    assert_eq!(rig.scene.corners, None);
    assert_eq!(rig.film(), film);
    rig.board.follow(Some(moved));
    rig.look();
    assert!(rig.scene.corners.is_some());
}

#[test]
fn lost_screen_takes_neither_the_panel_nor_the_recorded_place() {
    let [main, side] = monitors();
    let mut rig = Rig::new(Subject::Region);
    rig.drag(Point::new(3000.0, 200.0), Point::new(4000.0, 700.0));
    let region = rig.board.region;
    rig.click(Button::Record);
    rig.show(Stage::Running(State::Recording));
    assert_eq!(rig.sheet(Kind::Film).unwrap().scale, side.scale);
    rig.board.rearrange(vec![main.clone()]);
    rig.look();
    assert_eq!(rig.board.region, region);
    assert_eq!(rig.film().cut_to(&main.area), rig.film());
    rig.show(Stage::Choosing);
    assert_eq!(rig.board.region, region::usual(&main.area));
}

#[test]
fn screen_is_known_by_its_name_after_a_change() {
    let subject = Subject::Screen;
    let mut rig = Rig::with(subject, Video::default(), Point::new(3000.0, 700.0));
    let [main, side] = monitors();
    rig.board.rearrange(vec![side.clone(), main]);
    rig.click(Button::Record);
    assert_eq!(started(&rig.orders()), Some(&Target::Screen(side.name)));
}

#[test]
fn every_sheet_and_every_button_lies_on_one_screen() {
    let wide: &Ruler<'_> = &|text: &str, font: Font| ruler(text, font) * 1.5;
    for (width, height, scale) in [
        (1366.0, 768.0, 1.0),
        (1366.0, 768.0, 1.5),
        (800.0, 600.0, 2.0),
    ] {
        let screen = Monitor {
            name: String::new(),
            area: Area::sized(-500.0, 90.0, width, height),
            scale,
            maker: None,
        };
        let limits = screen.area;
        let video = Video {
            quality: Quality::Own,
            ..with_last_region(Bounds::sized(-400, 100, 300, 300))
        };
        let offered = vec![NVIDIA, PROCESSOR];
        let subject = Subject::Region;
        let mut board = Board::new(subject, video, offered, vec![screen], limits.center());
        for list in [List::Target, List::Quality, List::More, List::Ratio] {
            board.list = Some(list);
            let scene = board.scene(wide, NOW);
            assert!(scene.sheets.iter().any(|placed| placed.kind == Kind::List));
            for placed in &scene.sheets {
                assert_eq!(placed.place.cut_to(&limits), placed.place);
                for (button, area) in &placed.sheet.buttons {
                    let area = placed.on_screen(area);
                    let inside = area.cut_to(&placed.place.grown(0.01));
                    assert_eq!(inside, area, "{button:?}");
                }
            }
        }
    }
}
