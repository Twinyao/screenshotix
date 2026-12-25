use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::hotkey::Hotkey;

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
    pub update_not_genuine: &'static str,
    pub copied: &'static str,
    pub saved: &'static str,
    pub failed: &'static str,
    pub picture_too_large: &'static str,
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
    hotkey_repeated: "уже назначено другому снимку",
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
    update_not_genuine: "подпись обновления не подходит, осталась прежняя версия",
    copied: "Снимок скопирован",
    saved: "Снимок сохранён",
    failed: "Не получилось",
    picture_too_large: "картинка слишком большая",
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
    hotkey_repeated: "already used for another screenshot",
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
    update_not_genuine: "the signature of the update is wrong, the previous version stays",
    copied: "Screenshot copied",
    saved: "Screenshot saved",
    failed: "Something went wrong",
    picture_too_large: "the picture is too large",
};
