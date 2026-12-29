use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::hotkey::Hotkey;
use crate::recording::messages::Ending;
use crate::settings::video::{Codec, Compression, Maker, Quality, Size};

const MEGABYTE: u64 = 1_000_000;

static IS_RUSSIAN: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    System,
    Russian,
    English,
}

impl Language {
    fn is_russian(self) -> bool {
        match self {
            Self::System => sys_locale::get_locale().is_some_and(|locale| locale.starts_with("ru")),
            Self::Russian => true,
            Self::English => false,
        }
    }
}

pub struct Texts {
    pub save: &'static str,
    pub copy: &'static str,
    pub close: &'static str,
    pub print: &'static str,
    pub format: &'static str,
    pub undo: &'static str,
    pub color_and_size: &'static str,
    pub size: &'static str,
    pub tools: [&'static str; 10],
    pub take_shot: &'static str,
    pub scrolling_shot: &'static str,
    pub history: &'static str,
    pub quiet_mode: &'static str,
    pub quiet_mode_hint: &'static str,
    pub settings: &'static str,
    pub about: &'static str,
    pub exit: &'static str,
    pub capture: &'static str,
    pub what_to_capture: &'static str,
    pub modes: [&'static str; 5],
    pub search: &'static str,
    pub no_shots: &'static str,
    pub nothing_found: &'static str,
    pub today: &'static str,
    pub yesterday: &'static str,
    pub open_folder: &'static str,
    pub delete: &'static str,
    pub edit: &'static str,
    pub tabs: [&'static str; 3],
    pub language: &'static str,
    pub languages: [&'static str; 3],
    pub theme: &'static str,
    pub themes: [&'static str; 3],
    pub autostart: &'static str,
    pub shot_format: &'static str,
    pub after_shot: &'static str,
    pub after_shot_choices: [&'static str; 3],
    pub show_cursor: &'static str,
    pub press_keys: &'static str,
    pub no_hotkey: &'static str,
    hotkey_taken: &'static str,
    hotkey_taken_by_windows: &'static str,
    pub hotkey_not_allowed: &'static str,
    pub hotkey_repeated: &'static str,
    pub shots_folder: &'static str,
    pub change: &'static str,
    pub file_name: &'static str,
    pub file_name_example: &'static str,
    pub file_name_template: &'static str,
    pub desktop: &'static str,
    pub version: &'static str,
    pub license: &'static str,
    pub author: &'static str,
    pub check_for_updates: &'static str,
    pub checking: &'static str,
    pub latest_version: &'static str,
    pub new_version: &'static str,
    pub updates_not_checked: &'static str,
    pub update: &'static str,
    pub updating: &'static str,
    pub update_not_downloaded: &'static str,
    pub update_not_genuine: &'static str,
    pub copied: &'static str,
    pub saved: &'static str,
    pub failed: &'static str,
    pub picture_too_large: &'static str,
    pub recording: RecordingTexts,
    pub setup: SetupTexts,
    pub video: VideoTexts,
}

pub struct VideoTexts {
    pub sides: [&'static str; 2],
    pub what_to_record: &'static str,
    pub record_region: &'static str,
    pub record_window: &'static str,
    pub record_screen: &'static str,
    pub same_region: &'static str,
    pub window_way: &'static str,
    pub screen_way: &'static str,
    pub choose: &'static str,
    pub size: &'static str,
    original_size: &'static str,
    pub rate: &'static str,
    frames: &'static str,
    pub quality: &'static str,
    qualities: [&'static str; 6],
    megabits: &'static str,
    pub compression: &'static str,
    processor: &'static str,
    pub no_compression: &'static str,
    pub search_failed: &'static str,
    pub start_or_stop: &'static str,
    pub record: &'static str,
    pub stop: &'static str,
    pub pause: &'static str,
    pub resume: &'static str,
    endings: [&'static str; 5],
    pub deleted: &'static str,
    pub interrupted: &'static str,
    pub rest_is_kept: &'static str,
    pub kept_in: &'static str,
    pub nothing_recorded: &'static str,
    pub no_pictures: &'static str,
}

impl VideoTexts {
    pub fn size_name(&self, size: Size) -> String {
        size.lines().map_or_else(
            || self.original_size.to_owned(),
            |lines| format!("{lines}p"),
        )
    }

    pub fn frames(&self, rate: u32) -> String {
        format!("{rate} {}", self.frames)
    }

    pub const fn quality_name(&self, quality: Quality) -> &'static str {
        self.qualities[quality as usize]
    }

    pub fn megabits(&self, number: u32) -> String {
        format!("{number} {}", self.megabits)
    }

    pub fn compression_name(&self, compression: Compression) -> String {
        let codec = match compression.codec {
            Codec::H264 => "H.264",
            Codec::H265 => "H.265",
            Codec::Av1 => "AV1",
        };
        let maker = match compression.maker {
            Maker::Nvidia => "NVIDIA",
            Maker::Amd => "AMD",
            Maker::Intel => "Intel",
            Maker::Processor => self.processor,
        };
        format!("{codec} ({maker})")
    }

    pub const fn ending(&self, ending: Ending) -> &'static str {
        self.endings[ending as usize]
    }
}

pub struct RecordingTexts {
    pub record: &'static str,
    pub stop: &'static str,
    pub delete: &'static str,
    pub delete_question: &'static str,
    pub start_again: &'static str,
    result: &'static str,
    megabytes: &'static str,
    gigabytes: &'static str,
    decimal_mark: &'static str,
    pub countdown_and_cursor: &'static str,
    pub countdown: &'static str,
    pub no_countdown: &'static str,
    pub in_progress: &'static str,
    pub saving: &'static str,
    pub sides: &'static str,
    pub any_sides: &'static str,
    pub exact_size: &'static str,
    little_space: &'static str,
    minutes: [&'static str; 3],
    pub next_file: &'static str,
    pub file_lost: &'static str,
    pub not_stored: &'static str,
    pub understood: &'static str,
}

impl RecordingTexts {
    pub fn result(&self, width: u32, height: u32) -> String {
        format!("{} {width} × {height}", self.result)
    }

    pub fn file_size(&self, bytes: u64) -> String {
        let megabytes = ((bytes + MEGABYTE / 2) / MEGABYTE).max(1);
        if megabytes < 1_000 {
            return format!("{megabytes} {}", self.megabytes);
        }
        let tenths = (megabytes + 50) / 100;
        format!(
            "{}{}{} {}",
            tenths / 10,
            self.decimal_mark,
            tenths % 10,
            self.gigabytes
        )
    }

    pub fn little_space(&self, minutes: u32) -> String {
        let minutes = minutes.max(1);
        let [one, few, many] = self.minutes;
        let word = match (minutes % 10, minutes % 100) {
            (_, 11..=14) => many,
            (1, _) => one,
            (2..=4, _) => few,
            _ => many,
        };
        format!("{} {minutes} {word}", self.little_space)
    }
}

pub struct SetupTexts {
    pub title: &'static str,
    pub steps: [&'static str; 5],
    pub start: &'static str,
    pub closes_itself: &'static str,
    pub license: &'static str,
    pub folder_title: &'static str,
    pub folder: &'static str,
    needed_space: &'static str,
    megabytes: &'static str,
    pub add_to_menu: &'static str,
    pub add_to_desktop: &'static str,
    pub press_install: &'static str,
    pub installing: &'static str,
    pub wait: &'static str,
    pub copying: &'static str,
    pub done: &'static str,
    pub where_icon_is: &'static str,
    pub start_program: &'static str,
    pub start_with_windows: &'static str,
    pub cancel: &'static str,
    pub back: &'static str,
    pub next: &'static str,
    pub install: &'static str,
    pub finish: &'static str,
    pub uninstall: &'static str,
    pub uninstalled: &'static str,
}

impl SetupTexts {
    pub fn needed_space(&self, megabytes: u64) -> String {
        format!("{} {megabytes} {}", self.needed_space, self.megabytes)
    }
}

impl Texts {
    pub const fn refusal(&self, hotkey: Hotkey) -> &'static str {
        if hotkey.is_debugger_key() {
            self.hotkey_taken_by_windows
        } else {
            self.hotkey_taken
        }
    }

    pub fn failure(&self, error: &io::Error) -> String {
        format!("{}: {error}", self.failed)
    }

    pub fn current() -> &'static Self {
        Self::pick(IS_RUSSIAN.load(Ordering::Relaxed))
    }

    pub fn of(language: Language) -> &'static Self {
        Self::pick(language.is_russian())
    }

    pub fn switch_to(language: Language) {
        IS_RUSSIAN.store(language.is_russian(), Ordering::Relaxed);
    }

    const fn pick(is_russian: bool) -> &'static Self {
        if is_russian { &RUSSIAN } else { &ENGLISH }
    }
}

static RUSSIAN: Texts = Texts {
    save: "Сохранить",
    copy: "Копировать",
    close: "Закрыть",
    print: "Печать",
    format: "Выбрать формат",
    undo: "Отменить",
    color_and_size: "Цвет и размер",
    size: "Размер",
    tools: [
        "Перемещение",
        "Стрелка",
        "Линия",
        "Карандаш",
        "Маркер",
        "Прямоугольник",
        "Овал",
        "Текст",
        "Номера шагов",
        "Размытие",
    ],
    take_shot: "Сделать снимок",
    scrolling_shot: "Снимок с прокруткой",
    history: "История",
    quiet_mode: "Тихий режим",
    quiet_mode_hint: "Полноэкранные игры и приложения не будут сворачиваться во время снимка.\n\nОтключаются редактор и уведомления.",
    settings: "Настройки",
    about: "О программе",
    exit: "Выход",
    capture: "Съёмка",
    what_to_capture: "Что снимаем?",
    modes: [
        "Область",
        "Окно",
        "Весь экран",
        "Все мониторы",
        "С прокруткой",
    ],
    search: "Имя или дата",
    no_shots: "Здесь появятся сохранённые снимки",
    nothing_found: "Ничего не нашлось",
    today: "Сегодня",
    yesterday: "Вчера",
    open_folder: "Открыть папку",
    delete: "Удалить",
    edit: "Изменить",
    tabs: ["Общие", "Снимки", "Клавиши"],
    language: "Язык",
    languages: ["Как в системе", "Русский", "English"],
    theme: "Тема окна",
    themes: ["Как в системе", "Светлая", "Тёмная"],
    autostart: "Запускать вместе с Windows",
    shot_format: "Формат",
    after_shot: "После снимка",
    after_shot_choices: ["Открыть редактор", "Скопировать", "Сохранить в папку"],
    show_cursor: "Показывать курсор",
    press_keys: "Нажмите клавиши…",
    no_hotkey: "Не задано",
    hotkey_taken: "занято другой программой",
    hotkey_taken_by_windows: "занято Windows",
    hotkey_not_allowed: "такое сочетание использовать нельзя",
    hotkey_repeated: "уже назначено другому действию",
    shots_folder: "Папка для снимков",
    change: "Изменить",
    file_name: "Имя файла",
    file_name_example: "Получится",
    file_name_template: "{имя} - {дата} - {время}",
    desktop: "Рабочий стол",
    version: "Версия:",
    license: "Лицензия:",
    author: "Автор:",
    check_for_updates: "Проверить обновления",
    checking: "Проверяем…",
    latest_version: "последняя",
    new_version: "вышла",
    updates_not_checked: "проверить не удалось",
    update: "Обновить",
    updating: "Обновляем…",
    update_not_downloaded: "обновление не скачалось, осталась прежняя версия",
    update_not_genuine: "подпись обновления не подходит, осталась прежняя версия",
    copied: "Снимок скопирован",
    saved: "Снимок сохранён",
    failed: "Не получилось",
    picture_too_large: "картинка слишком большая",
    recording: RecordingTexts {
        record: "Записать",
        stop: "Стоп",
        delete: "Удалить запись",
        delete_question: "Удалить эту запись?",
        start_again: "Начать заново",
        result: "Получится",
        megabytes: "МБ",
        gigabytes: "ГБ",
        decimal_mark: ",",
        countdown_and_cursor: "Отсчёт и курсор",
        countdown: "Отсчёт, секунд",
        no_countdown: "Нет",
        in_progress: "Идёт запись видео",
        saving: "Видео сохраняется",
        sides: "Стороны",
        any_sides: "Любые",
        exact_size: "Точный размер",
        little_space: "На диске мало места: хватит примерно на",
        minutes: ["минуту", "минуты", "минут"],
        next_file: "Сбой видеокарты. Запись идёт дальше во втором файле",
        file_lost: "Начало записи не сохранилось. Запись идёт дальше",
        not_stored: "Настройки не сохранились. Выбор действует только сейчас",
        understood: "Понятно",
    },
    setup: SetupTexts {
        title: "Установка Screenshotix",
        steps: ["Начало", "Лицензия", "Папка", "Установка", "Готово"],
        start: "Программа установит Screenshotix на ваш компьютер.",
        closes_itself: "Если Screenshotix уже запущен, он закроется сам.",
        license: "Свободная программа, GNU GPL, версия 3. Соглашаться для использования не нужно.",
        folder_title: "Папка установки",
        folder: "Программа установит Screenshotix в следующую папку:",
        needed_space: "Требуется как минимум",
        megabytes: "МБ свободного дискового пространства.",
        add_to_menu: "Добавить значок в меню «Пуск»",
        add_to_desktop: "Добавить значок на рабочий стол",
        press_install: "Нажмите «Установить», чтобы продолжить.",
        installing: "Устанавливаем",
        wait: "Подождите, это займёт несколько секунд.",
        copying: "Копируем файлы…",
        done: "Screenshotix установлен",
        where_icon_is: "Значок программы появится в трее, рядом с часами.",
        start_program: "Запустить программу",
        start_with_windows: "Запускать программу при старте Windows",
        cancel: "Отмена",
        back: "Назад",
        next: "Далее",
        install: "Установить",
        finish: "Готово",
        uninstall: "Вы действительно хотите удалить Screenshotix и все компоненты программы?",
        uninstalled: "Программа Screenshotix была полностью удалена с вашего компьютера.",
    },
    video: VideoTexts {
        sides: ["Снимок", "Видео"],
        what_to_record: "Что записываем?",
        record_region: "Записать область",
        record_window: "Записать окно",
        record_screen: "Записать экран",
        same_region: "Та же область",
        window_way: "выбрать окно щелчком",
        screen_way: "весь монитор",
        choose: "Выбрать",
        size: "Разрешение",
        original_size: "Исходное",
        rate: "Кадров в секунду",
        frames: "к/с",
        quality: "Качество",
        qualities: [
            "Низкое",
            "Среднее",
            "Высокое",
            "Очень высокое",
            "Максимальное",
            "Свой битрейт",
        ],
        megabits: "Мбит/с",
        compression: "Сжатие",
        processor: "процессор",
        no_compression: "В Windows нет компонентов для записи видео",
        search_failed: "Не получилось проверить видеокарту",
        start_or_stop: "Начать и остановить запись",
        record: "Записать видео",
        stop: "Остановить запись",
        pause: "Пауза",
        resume: "Продолжить",
        endings: [
            "Видео сохранено",
            "Окно закрылось, запись остановлена",
            "На диске кончилось место, запись остановлена",
            "Компьютер уснул, запись остановлена",
            "Запись остановилась из-за ошибки",
        ],
        deleted: "Запись удалена",
        interrupted: "Запись прервалась",
        rest_is_kept: "Записанное не пропало. Нажмите, чтобы открыть папку",
        kept_in: "Записанное лежит здесь:",
        nothing_recorded: "Попробуйте ещё раз",
        no_pictures: "Не записалось ни одного кадра. Попробуйте ещё раз",
    },
};

static ENGLISH: Texts = Texts {
    save: "Save",
    copy: "Copy",
    close: "Close",
    print: "Print",
    format: "Choose a format",
    undo: "Undo",
    color_and_size: "Color and size",
    size: "Size",
    tools: [
        "Move",
        "Arrow",
        "Line",
        "Pencil",
        "Marker",
        "Rectangle",
        "Oval",
        "Text",
        "Step numbers",
        "Blur",
    ],
    take_shot: "Take a screenshot",
    scrolling_shot: "Scrolling screenshot",
    history: "History",
    quiet_mode: "Quiet mode",
    quiet_mode_hint: "Full-screen games and programs are not minimized while a screenshot is taken.\n\nThe editor and the notifications are turned off.",
    settings: "Settings",
    about: "About",
    exit: "Exit",
    capture: "Capture",
    what_to_capture: "What to capture?",
    modes: [
        "Region",
        "Window",
        "Whole screen",
        "All monitors",
        "Scrolling",
    ],
    search: "Name or date",
    no_shots: "Saved screenshots will appear here",
    nothing_found: "Nothing found",
    today: "Today",
    yesterday: "Yesterday",
    open_folder: "Open folder",
    delete: "Delete",
    edit: "Edit",
    tabs: ["General", "Screenshots", "Hotkeys"],
    language: "Language",
    languages: ["Same as system", "Русский", "English"],
    theme: "Window theme",
    themes: ["Same as system", "Light", "Dark"],
    autostart: "Start with Windows",
    shot_format: "Format",
    after_shot: "After a screenshot",
    after_shot_choices: ["Open the editor", "Copy", "Save to the folder"],
    show_cursor: "Show the cursor",
    press_keys: "Press keys…",
    no_hotkey: "Not set",
    hotkey_taken: "used by another program",
    hotkey_taken_by_windows: "used by Windows",
    hotkey_not_allowed: "this hotkey cannot be used",
    hotkey_repeated: "already used for another action",
    shots_folder: "Folder for screenshots",
    change: "Change",
    file_name: "File name",
    file_name_example: "Result",
    file_name_template: "{name} - {date} - {time}",
    desktop: "Desktop",
    version: "Version:",
    license: "License:",
    author: "Author:",
    check_for_updates: "Check for updates",
    checking: "Checking…",
    latest_version: "up to date",
    new_version: "new version",
    updates_not_checked: "could not check",
    update: "Update",
    updating: "Updating…",
    update_not_downloaded: "the update was not downloaded, the previous version stays",
    update_not_genuine: "the signature of the update is wrong, the previous version stays",
    copied: "Screenshot copied",
    saved: "Screenshot saved",
    failed: "Something went wrong",
    picture_too_large: "the picture is too large",
    recording: RecordingTexts {
        record: "Record",
        stop: "Stop",
        delete: "Delete the recording",
        delete_question: "Delete this recording?",
        start_again: "Start again",
        result: "Result:",
        megabytes: "MB",
        gigabytes: "GB",
        decimal_mark: ".",
        countdown_and_cursor: "Countdown and cursor",
        countdown: "Countdown, seconds",
        no_countdown: "None",
        in_progress: "Recording a video",
        saving: "Saving the video",
        sides: "Aspect ratio",
        any_sides: "Any",
        exact_size: "Exact size",
        little_space: "Little space on the disk: enough for about",
        minutes: ["minute", "minutes", "minutes"],
        next_file: "The graphics card failed. The recording goes on in a second file",
        file_lost: "The beginning was not saved. The recording goes on",
        not_stored: "The settings were not saved. The choice applies only now",
        understood: "Got it",
    },
    setup: SetupTexts {
        title: "Screenshotix Setup",
        steps: ["Start", "License", "Folder", "Installation", "Done"],
        start: "Setup will install Screenshotix on your computer.",
        closes_itself: "If Screenshotix is running, it will close by itself.",
        license: "Free software, GNU GPL version 3. You do not have to accept it to use the program.",
        folder_title: "Destination folder",
        folder: "Setup will install Screenshotix into the following folder:",
        needed_space: "At least",
        megabytes: "MB of free disk space is required.",
        add_to_menu: "Add an icon to the Start menu",
        add_to_desktop: "Add an icon to the desktop",
        press_install: "To continue, click Install.",
        installing: "Installing",
        wait: "Please wait, this takes a few seconds.",
        copying: "Copying files…",
        done: "Screenshotix is installed",
        where_icon_is: "The icon of the program will appear in the tray, next to the clock.",
        start_program: "Start the program",
        start_with_windows: "Start the program with Windows",
        cancel: "Cancel",
        back: "Back",
        next: "Next",
        install: "Install",
        finish: "Finish",
        uninstall: "Are you sure you want to completely remove Screenshotix and all of its components?",
        uninstalled: "Screenshotix was successfully removed from your computer.",
    },
    video: VideoTexts {
        sides: ["Screenshot", "Video"],
        what_to_record: "What to record?",
        record_region: "Record a region",
        record_window: "Record a window",
        record_screen: "Record the screen",
        same_region: "Same region",
        window_way: "click a window",
        screen_way: "the whole monitor",
        choose: "Choose",
        size: "Resolution",
        original_size: "Original",
        rate: "Frames per second",
        frames: "fps",
        quality: "Quality",
        qualities: [
            "Low",
            "Medium",
            "High",
            "Very high",
            "Highest",
            "Own bitrate",
        ],
        megabits: "Mbit/s",
        compression: "Compression",
        processor: "processor",
        no_compression: "Windows has no components for recording video",
        search_failed: "The graphics card could not be checked",
        start_or_stop: "Start and stop recording",
        record: "Record a video",
        stop: "Stop recording",
        pause: "Pause",
        resume: "Resume",
        endings: [
            "Video saved",
            "The window was closed, recording stopped",
            "The disk is full, recording stopped",
            "The computer went to sleep, recording stopped",
            "Recording stopped because of an error",
        ],
        deleted: "Recording deleted",
        interrupted: "Recording was interrupted",
        rest_is_kept: "What was recorded is not lost. Click to open the folder",
        kept_in: "What was recorded is here:",
        nothing_recorded: "Try again",
        no_pictures: "Not a single frame was recorded. Try again",
    },
};

#[cfg(test)]
mod tests {
    use super::*;

    const TITLE_LIMIT: usize = 63;

    #[test]
    fn titles_about_videos_fit_into_a_notification() {
        for texts in [&RUSSIAN, &ENGLISH] {
            let video = &texts.video;
            for title in [video.deleted, video.interrupted]
                .iter()
                .chain(&video.endings)
            {
                assert!(title.encode_utf16().count() <= TITLE_LIMIT, "{title}");
            }
        }
    }

    #[test]
    fn choices_of_a_video_are_named() {
        let video = &RUSSIAN.video;
        let by = |codec, maker| video.compression_name(Compression { codec, maker });
        assert_eq!(by(Codec::H264, Maker::Nvidia), "H.264 (NVIDIA)");
        assert_eq!(by(Codec::Av1, Maker::Processor), "AV1 (процессор)");
        assert_eq!(video.size_name(Size::Original), "Исходное");
        assert_eq!(video.size_name(Size::Lines1080), "1080p");
        assert_eq!(video.frames(60), "60 к/с");
        assert_eq!(video.megabits(12), "12 Мбит/с");
        for (quality, name) in Quality::ALL.into_iter().zip(video.qualities) {
            assert_eq!(video.quality_name(quality), name);
        }
        assert_eq!(video.ending(Ending::Broken), video.endings[4]);
    }

    #[test]
    fn file_size_grows_from_megabytes_to_gigabytes() {
        let [russian, english] = [&RUSSIAN.recording, &ENGLISH.recording];
        for (bytes, expected) in [
            (0, "1 МБ"),
            (1_499_999, "1 МБ"),
            (998_700_000, "999 МБ"),
            (999_500_000, "1,0 ГБ"),
            (12_340_000_000, "12,3 ГБ"),
        ] {
            assert_eq!(russian.file_size(bytes), expected);
        }
        assert_eq!(english.file_size(1_960_000_000), "2.0 GB");
    }

    #[test]
    fn minutes_agree_with_their_number() {
        for (minutes, ending) in [
            (0, "1 минуту"),
            (1, "1 минуту"),
            (3, "3 минуты"),
            (6, "6 минут"),
            (11, "11 минут"),
            (13, "13 минут"),
            (21, "21 минуту"),
            (112, "112 минут"),
        ] {
            let text = RUSSIAN.recording.little_space(minutes);
            assert!(text.ends_with(ending), "{text}");
        }
    }
}
