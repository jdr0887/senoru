use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use chrono::Utc;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};
use magic_crypt::MagicCryptTrait;
use passwords::{analyzer, scorer, PasswordGenerator};
use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Position, Rect, Size},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, List, ListItem, Paragraph, Wrap},
    DefaultTerminal, Frame,
};
use tui_scrollview::{ScrollView, ScrollViewState, ScrollbarVisibility};
use tui_textarea::TextArea;

use crate::item_actions;
use crate::models;
use crate::APP_CORE;

// --- Helper for Centered Modal Popups ---
fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

fn quality_color(score: f64) -> Color {
    if score < 40.0 {
        Color::Red
    } else if score < 70.0 {
        Color::Yellow
    } else {
        Color::Green
    }
}

// --- App State ---

pub enum Screen {
    Unlock,
    Main,
}

#[derive(PartialEq, Eq)]
pub enum ActivePane {
    Search,
    NotesList,
    Editor,
}

pub struct DirEntryItem {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

pub struct FilePickerState {
    pub current_dir: PathBuf,
    pub entries: Vec<DirEntryItem>,
    pub selected: usize,
    pub error: Option<String>,
}

impl FilePickerState {
    pub fn new() -> Self {
        let initial_dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let mut state = Self {
            current_dir: initial_dir,
            entries: Vec::new(),
            selected: 0,
            error: None,
        };
        state.refresh();
        state
    }

    pub fn refresh(&mut self) {
        self.entries.clear();
        self.error = None;

        if let Some(parent) = self.current_dir.parent() {
            self.entries.push(DirEntryItem {
                name: ".. (Up)".to_string(),
                path: parent.to_path_buf(),
                is_dir: true,
            });
        }

        match fs::read_dir(&self.current_dir) {
            Ok(read_dir) => {
                let mut dirs = Vec::new();
                let mut files = Vec::new();

                for entry in read_dir.flatten() {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();
                    let is_dir = path.is_dir();
                    let item = DirEntryItem { name, path, is_dir };
                    if is_dir {
                        dirs.push(item);
                    } else {
                        files.push(item);
                    }
                }
                dirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
                files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
                self.entries.extend(dirs);
                self.entries.extend(files);
            }
            Err(e) => {
                self.error = Some(format!("Error reading directory: {}", e));
            }
        }
        if self.selected >= self.entries.len() && !self.entries.is_empty() {
            self.selected = self.entries.len() - 1;
        }
    }
}

pub struct PasswordGenState {
    pub include_numbers: bool,
    pub include_uppercase: bool,
    pub include_symbols: bool,
    pub length: usize,
    pub count: usize,
    pub generated: Vec<(String, f64)>,
    pub selected_password: usize,
    pub focus: usize, // 0: numbers, 1: upper, 2: symbols, 3: length, 4: count, 5: generate_btn, 6: list
}

impl PasswordGenState {
    pub fn new() -> Self {
        let mut s = Self {
            include_numbers: true,
            include_uppercase: true,
            include_symbols: true,
            length: 16,
            count: 5,
            generated: Vec::new(),
            selected_password: 0,
            focus: 5, // focus Generate button by default
        };
        s.generate();
        s
    }

    pub fn generate(&mut self) {
        let generator = PasswordGenerator::new()
            .spaces(false)
            .exclude_similar_characters(true)
            .strict(true)
            .lowercase_letters(true)
            .numbers(self.include_numbers)
            .symbols(self.include_symbols)
            .uppercase_letters(self.include_uppercase)
            .length(self.length);

        if let Ok(passwords) = generator.generate(self.count) {
            self.generated = passwords
                .into_iter()
                .map(|pwd| {
                    let score = scorer::score(&analyzer::analyze(&pwd));
                    (pwd, score)
                })
                .collect();
            self.selected_password = 0;
        }
    }
}

pub struct ChangeKeyState {
    pub current_key: String,
    pub current_score: f64,
    pub new_key: String,
    pub new_score: f64,
    pub focus: usize, // 0: current_key, 1: new_key
    pub error: Option<String>,
}

impl ChangeKeyState {
    pub fn new() -> Self {
        Self {
            current_key: String::new(),
            current_score: 0.0,
            new_key: String::new(),
            new_score: 0.0,
            focus: 0,
            error: None,
        }
    }
}

pub enum ActiveModal {
    None,
    NewNote { title: String },
    RenameNote { title: String },
    DeleteConfirm { id: i32, title: String },
    PasswordGenerator(PasswordGenState),
    ChangeMasterKey(ChangeKeyState),
    ExportConfirm,
    ImportFile(FilePickerState),
    About,
    Message { title: String, content: String, is_error: bool },
}

pub struct App {
    pub screen: Screen,
    pub should_quit: bool,

    // Unlock screen
    pub unlock_key: String,
    pub unlock_score: f64,
    pub unlock_error: Option<String>,

    // Main screen
    pub notes: Vec<models::Item>,
    pub filtered_indices: Vec<usize>,
    pub selected_index: usize,
    pub notes_scroll_state: ScrollViewState,
    pub search_query: String,
    pub editor: TextArea<'static>,
    pub active_pane: ActivePane,
    pub has_unsaved_changes: bool,
    pub status_message: Option<(String, bool)>,

    // Modal
    pub active_modal: ActiveModal,
}

impl App {
    pub fn new() -> Self {
        let mut editor = TextArea::default();
        editor.set_block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title("Note Editor"));
        editor.set_cursor_line_style(Style::default());

        Self {
            screen: Screen::Unlock,
            should_quit: false,

            unlock_key: String::new(),
            unlock_score: 0.0,
            unlock_error: None,

            notes: Vec::new(),
            filtered_indices: Vec::new(),
            selected_index: 0,
            notes_scroll_state: ScrollViewState::default(),
            search_query: String::new(),
            editor,
            active_pane: ActivePane::NotesList,
            has_unsaved_changes: false,
            status_message: None,

            active_modal: ActiveModal::None,
        }
    }

    pub fn load_notes(&mut self) -> Result<(), Box<dyn Error>> {
        self.notes = item_actions::find_all(None)?;
        self.apply_filter();
        if self.selected_index >= self.filtered_indices.len() {
            self.selected_index = if self.filtered_indices.is_empty() { 0 } else { self.filtered_indices.len() - 1 };
        }
        self.load_selected_note_into_editor();
        Ok(())
    }

    pub fn apply_filter(&mut self) {
        if self.search_query.trim().is_empty() {
            self.filtered_indices = (0..self.notes.len()).collect();
        } else {
            let q = self.search_query.to_lowercase();
            self.filtered_indices = self
                .notes
                .iter()
                .enumerate()
                .filter(|(_, item)| item.title.to_lowercase().contains(&q))
                .map(|(idx, _)| idx)
                .collect();
        }

        if self.selected_index >= self.filtered_indices.len() {
            self.selected_index = if self.filtered_indices.is_empty() { 0 } else { self.filtered_indices.len() - 1 };
        }
    }

    pub fn load_selected_note_into_editor(&mut self) {
        if let Some(&note_idx) = self.filtered_indices.get(self.selected_index) {
            if let Some(note) = self.notes.get(note_idx) {
                let mc_guard = APP_CORE.magic_crypt.lock().unwrap();
                if let Some(mc) = mc_guard.as_ref() {
                    let content = note.decrypt_contents(mc).unwrap_or_else(|e| format!("Error decrypting note: {}", e));
                    let lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();
                    let mut new_editor = if lines.is_empty() { TextArea::default() } else { TextArea::new(lines) };
                    new_editor.set_block(
                        Block::default()
                            .borders(Borders::ALL)
                            .border_type(BorderType::Rounded)
                            .title(format!(" Note: {} ", note.title)),
                    );
                    new_editor.set_cursor_line_style(Style::default());
                    self.editor = new_editor;
                    self.has_unsaved_changes = false;
                    return;
                }
            }
        }
        let mut empty_editor = TextArea::default();
        empty_editor.set_block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(" Note Editor (Empty) "));
        self.editor = empty_editor;
        self.has_unsaved_changes = false;
    }

    pub fn save_current_note(&mut self) -> Result<(), Box<dyn Error>> {
        if let Some(&note_idx) = self.filtered_indices.get(self.selected_index) {
            if let Some(note) = self.notes.get_mut(note_idx) {
                let mc_guard = APP_CORE.magic_crypt.lock().unwrap();
                if let Some(mc) = mc_guard.as_ref() {
                    let content = self.editor.lines().join("\n");
                    note.contents = Some(mc.encrypt_str_to_base64(content));
                    note.date_last_modified = Utc::now().naive_utc();
                    item_actions::update(note)?;
                    self.has_unsaved_changes = false;
                    self.status_message = Some((format!("Saved note '{}'", note.title), false));
                }
            }
        }
        Ok(())
    }

    pub fn try_unlock(&mut self) -> Result<bool, Box<dyn Error>> {
        if self.unlock_key.is_empty() {
            self.unlock_error = Some("Master key cannot be empty".to_string());
            return Ok(false);
        }

        let mc = new_magic_crypt!(self.unlock_key.clone(), 256);
        let items = item_actions::find_all(Some(1))?;
        if let Some(first_item) = items.first() {
            match first_item.decrypt_contents(&mc) {
                Ok(_) => {
                    let mut guard = APP_CORE.magic_crypt.lock().unwrap();
                    *guard = Some(mc);
                    drop(guard);
                    self.screen = Screen::Main;
                    self.unlock_key.clear();
                    self.unlock_error = None;
                    self.load_notes()?;
                    Ok(true)
                }
                Err(e) => {
                    self.unlock_error = Some(format!("Invalid key: {}", e));
                    Ok(false)
                }
            }
        } else {
            // First run, notebook is empty
            let mut guard = APP_CORE.magic_crypt.lock().unwrap();
            *guard = Some(mc);
            drop(guard);
            self.screen = Screen::Main;
            self.unlock_key.clear();
            self.unlock_error = None;
            self.load_notes()?;
            Ok(true)
        }
    }
}

// --- Main Event Loop ---

pub fn run(terminal: &mut DefaultTerminal) -> Result<(), Box<dyn Error>> {
    let mut app = App::new();

    loop {
        terminal.draw(|f| ui(f, &mut app))?;

        if app.should_quit {
            break;
        }

        if event::poll(Duration::from_millis(100))? {
            if let Event::Key(key) = event::read()? {
                handle_key_event(&mut app, key)?;
            }
        }
    }

    Ok(())
}

fn handle_key_event(app: &mut App, key: KeyEvent) -> Result<(), Box<dyn Error>> {
    // If a modal is active, modal takes all key events
    match &mut app.active_modal {
        ActiveModal::None => {
            // Global shortcuts
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                match key.code {
                    KeyCode::Char('q') | KeyCode::Char('c') => {
                        app.should_quit = true;
                        return Ok(());
                    }
                    KeyCode::Char('n') => {
                        app.active_modal = ActiveModal::NewNote { title: String::new() };
                        return Ok(());
                    }
                    KeyCode::Char('s') => {
                        app.save_current_note()?;
                        return Ok(());
                    }
                    KeyCode::Char('r') => {
                        if let Some(&note_idx) = app.filtered_indices.get(app.selected_index) {
                            if let Some(note) = app.notes.get(note_idx) {
                                app.active_modal = ActiveModal::RenameNote { title: note.title.clone() };
                            }
                        }
                        return Ok(());
                    }
                    KeyCode::Char('d') => {
                        if let Some(&note_idx) = app.filtered_indices.get(app.selected_index) {
                            if let Some(note) = app.notes.get(note_idx) {
                                app.active_modal = ActiveModal::DeleteConfirm {
                                    id: note.id,
                                    title: note.title.clone(),
                                };
                            }
                        }
                        return Ok(());
                    }
                    KeyCode::Char('f') => {
                        app.active_pane = ActivePane::Search;
                        return Ok(());
                    }
                    KeyCode::Char('g') => {
                        app.active_modal = ActiveModal::PasswordGenerator(PasswordGenState::new());
                        return Ok(());
                    }
                    KeyCode::Char('k') => {
                        app.active_modal = ActiveModal::ChangeMasterKey(ChangeKeyState::new());
                        return Ok(());
                    }
                    KeyCode::Char('e') => {
                        app.active_modal = ActiveModal::ExportConfirm;
                        return Ok(());
                    }
                    KeyCode::Char('i') => {
                        app.active_modal = ActiveModal::ImportFile(FilePickerState::new());
                        return Ok(());
                    }
                    KeyCode::Char('a') => {
                        app.active_modal = ActiveModal::About;
                        return Ok(());
                    }
                    _ => {}
                }
            }

            match app.screen {
                Screen::Unlock => handle_unlock_keys(app, key)?,
                Screen::Main => handle_main_keys(app, key)?,
            }
        }
        ActiveModal::NewNote { .. } => handle_new_note_keys(app, key)?,
        ActiveModal::RenameNote { .. } => handle_rename_note_keys(app, key)?,
        ActiveModal::DeleteConfirm { .. } => handle_delete_confirm_keys(app, key)?,
        ActiveModal::PasswordGenerator(_) => handle_password_gen_keys(app, key)?,
        ActiveModal::ChangeMasterKey(_) => handle_change_key_keys(app, key)?,
        ActiveModal::ExportConfirm => handle_export_confirm_keys(app, key)?,
        ActiveModal::ImportFile(_) => handle_import_file_keys(app, key)?,
        ActiveModal::About => {
            if key.code == KeyCode::Esc || key.code == KeyCode::Enter {
                app.active_modal = ActiveModal::None;
            }
        }
        ActiveModal::Message { .. } => {
            if key.code == KeyCode::Esc || key.code == KeyCode::Enter {
                app.active_modal = ActiveModal::None;
            }
        }
    }

    Ok(())
}

fn handle_unlock_keys(app: &mut App, key: KeyEvent) -> Result<(), Box<dyn Error>> {
    match key.code {
        KeyCode::Esc => {
            app.should_quit = true;
        }
        KeyCode::Enter => {
            app.try_unlock()?;
        }
        KeyCode::Backspace => {
            app.unlock_key.pop();
            app.unlock_score = scorer::score(&analyzer::analyze(&app.unlock_key));
            app.unlock_error = None;
        }
        KeyCode::Char(c) => {
            app.unlock_key.push(c);
            app.unlock_score = scorer::score(&analyzer::analyze(&app.unlock_key));
            app.unlock_error = None;
        }
        _ => {}
    }
    Ok(())
}

fn handle_main_keys(app: &mut App, key: KeyEvent) -> Result<(), Box<dyn Error>> {
    match key.code {
        KeyCode::Tab => {
            app.active_pane = match app.active_pane {
                ActivePane::Search => ActivePane::NotesList,
                ActivePane::NotesList => ActivePane::Editor,
                ActivePane::Editor => ActivePane::Search,
            };
            return Ok(());
        }
        KeyCode::BackTab => {
            app.active_pane = match app.active_pane {
                ActivePane::Search => ActivePane::Editor,
                ActivePane::NotesList => ActivePane::Search,
                ActivePane::Editor => ActivePane::NotesList,
            };
            return Ok(());
        }
        KeyCode::Esc => {
            if app.active_pane == ActivePane::Editor || app.active_pane == ActivePane::Search {
                app.active_pane = ActivePane::NotesList;
            }
            return Ok(());
        }
        _ => {}
    }

    match app.active_pane {
        ActivePane::Search => match key.code {
            KeyCode::Char(c) => {
                app.search_query.push(c);
                app.apply_filter();
                app.load_selected_note_into_editor();
            }
            KeyCode::Backspace => {
                app.search_query.pop();
                app.apply_filter();
                app.load_selected_note_into_editor();
            }
            KeyCode::Down | KeyCode::Enter => {
                app.active_pane = ActivePane::NotesList;
            }
            _ => {}
        },
        ActivePane::NotesList => match key.code {
            KeyCode::Up => {
                if app.selected_index > 0 {
                    if app.has_unsaved_changes {
                        let _ = app.save_current_note();
                    }
                    app.selected_index -= 1;
                    app.load_selected_note_into_editor();
                }
            }
            KeyCode::Down => {
                if !app.filtered_indices.is_empty() && app.selected_index + 1 < app.filtered_indices.len() {
                    if app.has_unsaved_changes {
                        let _ = app.save_current_note();
                    }
                    app.selected_index += 1;
                    app.load_selected_note_into_editor();
                }
            }
            KeyCode::PageUp => {
                if app.selected_index > 0 {
                    if app.has_unsaved_changes {
                        let _ = app.save_current_note();
                    }
                    app.selected_index = app.selected_index.saturating_sub(10);
                    app.load_selected_note_into_editor();
                }
            }
            KeyCode::PageDown => {
                if !app.filtered_indices.is_empty() && app.selected_index + 1 < app.filtered_indices.len() {
                    if app.has_unsaved_changes {
                        let _ = app.save_current_note();
                    }
                    app.selected_index = (app.selected_index + 10).min(app.filtered_indices.len() - 1);
                    app.load_selected_note_into_editor();
                }
            }
            KeyCode::Home => {
                if app.selected_index > 0 {
                    if app.has_unsaved_changes {
                        let _ = app.save_current_note();
                    }
                    app.selected_index = 0;
                    app.load_selected_note_into_editor();
                }
            }
            KeyCode::End => {
                if !app.filtered_indices.is_empty() && app.selected_index + 1 < app.filtered_indices.len() {
                    if app.has_unsaved_changes {
                        let _ = app.save_current_note();
                    }
                    app.selected_index = app.filtered_indices.len() - 1;
                    app.load_selected_note_into_editor();
                }
            }
            KeyCode::Enter | KeyCode::Right => {
                app.active_pane = ActivePane::Editor;
            }
            _ => {}
        },
        ActivePane::Editor => {
            // Forward input to tui_textarea
            app.editor.input(key);
            app.has_unsaved_changes = true;
        }
    }

    Ok(())
}

fn handle_new_note_keys(app: &mut App, key: KeyEvent) -> Result<(), Box<dyn Error>> {
    if let ActiveModal::NewNote { ref mut title } = app.active_modal {
        match key.code {
            KeyCode::Esc => {
                app.active_modal = ActiveModal::None;
            }
            KeyCode::Enter => {
                let note_title = if title.trim().is_empty() { "Untitled".to_string() } else { title.trim().to_string() };

                let mut new_item = models::NewItem::new(note_title);
                let mc_guard = APP_CORE.magic_crypt.lock().unwrap();
                if let Some(mc) = mc_guard.as_ref() {
                    new_item.contents = Some(mc.encrypt_str_to_base64("Enter text here"));
                    item_actions::insert(&new_item)?;
                }
                drop(mc_guard);

                app.active_modal = ActiveModal::None;
                app.search_query.clear();
                app.load_notes()?;
                // Select newly created note
                if let Some(idx) = app.notes.iter().position(|n| n.title == new_item.title) {
                    app.selected_index = idx;
                    app.load_selected_note_into_editor();
                }
                app.active_pane = ActivePane::Editor;
            }
            KeyCode::Backspace => {
                title.pop();
            }
            KeyCode::Char(c) => {
                title.push(c);
            }
            _ => {}
        }
    }
    Ok(())
}

fn handle_rename_note_keys(app: &mut App, key: KeyEvent) -> Result<(), Box<dyn Error>> {
    let mut do_rename = None;
    if let ActiveModal::RenameNote { ref mut title } = app.active_modal {
        match key.code {
            KeyCode::Esc => {
                app.active_modal = ActiveModal::None;
                return Ok(());
            }
            KeyCode::Enter => {
                if !title.trim().is_empty() {
                    do_rename = Some(title.trim().to_string());
                } else {
                    app.active_modal = ActiveModal::None;
                    return Ok(());
                }
            }
            KeyCode::Backspace => {
                title.pop();
            }
            KeyCode::Char(c) => {
                title.push(c);
            }
            _ => {}
        }
    }

    if let Some(new_title) = do_rename {
        if let Some(&note_idx) = app.filtered_indices.get(app.selected_index) {
            if let Some(note) = app.notes.get_mut(note_idx) {
                note.title = new_title;
                note.date_last_modified = Utc::now().naive_utc();
                item_actions::update(note)?;
            }
        }
        app.active_modal = ActiveModal::None;
        app.load_notes()?;
    }
    Ok(())
}

fn handle_delete_confirm_keys(app: &mut App, key: KeyEvent) -> Result<(), Box<dyn Error>> {
    let mut to_delete = None;
    if let ActiveModal::DeleteConfirm { id, .. } = app.active_modal {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                to_delete = Some(id);
            }
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                app.active_modal = ActiveModal::None;
            }
            _ => {}
        }
    }

    if let Some(id) = to_delete {
        item_actions::delete(&id)?;
        app.active_modal = ActiveModal::None;
        app.load_notes()?;
    }
    Ok(())
}

fn handle_password_gen_keys(app: &mut App, key: KeyEvent) -> Result<(), Box<dyn Error>> {
    if let ActiveModal::PasswordGenerator(ref mut state) = app.active_modal {
        match key.code {
            KeyCode::Esc => {
                app.active_modal = ActiveModal::None;
            }
            KeyCode::Tab | KeyCode::Down => {
                state.focus = (state.focus + 1) % 7;
            }
            KeyCode::BackTab | KeyCode::Up => {
                state.focus = if state.focus == 0 { 6 } else { state.focus - 1 };
            }
            KeyCode::Char(' ') | KeyCode::Enter => match state.focus {
                0 => state.include_numbers = !state.include_numbers,
                1 => state.include_uppercase = !state.include_uppercase,
                2 => state.include_symbols = !state.include_symbols,
                3 => {
                    let lengths = [8, 12, 16, 20, 24, 32];
                    if let Some(pos) = lengths.iter().position(|&l| l == state.length) {
                        state.length = lengths[(pos + 1) % lengths.len()];
                    } else {
                        state.length = 16;
                    }
                }
                4 => {
                    let counts = [1, 5, 10, 15];
                    if let Some(pos) = counts.iter().position(|&c| c == state.count) {
                        state.count = counts[(pos + 1) % counts.len()];
                    } else {
                        state.count = 5;
                    }
                }
                5 => state.generate(),
                _ => {}
            },
            KeyCode::Left => match state.focus {
                3 => {
                    let lengths = [8, 12, 16, 20, 24, 32];
                    if let Some(pos) = lengths.iter().position(|&l| l == state.length) {
                        state.length = if pos == 0 { lengths[lengths.len() - 1] } else { lengths[pos - 1] };
                    }
                }
                4 => {
                    let counts = [1, 5, 10, 15];
                    if let Some(pos) = counts.iter().position(|&c| c == state.count) {
                        state.count = if pos == 0 { counts[counts.len() - 1] } else { counts[pos - 1] };
                    }
                }
                _ => {}
            },
            KeyCode::Right => match state.focus {
                3 => {
                    let lengths = [8, 12, 16, 20, 24, 32];
                    if let Some(pos) = lengths.iter().position(|&l| l == state.length) {
                        state.length = lengths[(pos + 1) % lengths.len()];
                    }
                }
                4 => {
                    let counts = [1, 5, 10, 15];
                    if let Some(pos) = counts.iter().position(|&c| c == state.count) {
                        state.count = counts[(pos + 1) % counts.len()];
                    }
                }
                _ => {}
            },
            KeyCode::Char('r') | KeyCode::Char('R') | KeyCode::Char('g') | KeyCode::Char('G') => {
                state.generate();
            }
            _ => {}
        }
    }
    Ok(())
}

fn handle_change_key_keys(app: &mut App, key: KeyEvent) -> Result<(), Box<dyn Error>> {
    let mut execute_change = false;
    if let ActiveModal::ChangeMasterKey(ref mut state) = app.active_modal {
        match key.code {
            KeyCode::Esc => {
                app.active_modal = ActiveModal::None;
                return Ok(());
            }
            KeyCode::Tab | KeyCode::Down => {
                state.focus = (state.focus + 1) % 2;
            }
            KeyCode::BackTab | KeyCode::Up => {
                state.focus = if state.focus == 0 { 1 } else { 0 };
            }
            KeyCode::Enter => {
                execute_change = true;
            }
            KeyCode::Backspace => {
                if state.focus == 0 {
                    state.current_key.pop();
                    state.current_score = scorer::score(&analyzer::analyze(&state.current_key));
                } else {
                    state.new_key.pop();
                    state.new_score = scorer::score(&analyzer::analyze(&state.new_key));
                }
                state.error = None;
            }
            KeyCode::Char(c) => {
                if state.focus == 0 {
                    state.current_key.push(c);
                    state.current_score = scorer::score(&analyzer::analyze(&state.current_key));
                } else {
                    state.new_key.push(c);
                    state.new_score = scorer::score(&analyzer::analyze(&state.new_key));
                }
                state.error = None;
            }
            _ => {}
        }
    }

    if execute_change {
        let (current_key, new_key, new_score) = match &app.active_modal {
            ActiveModal::ChangeMasterKey(s) => (s.current_key.clone(), s.new_key.clone(), s.new_score),
            _ => return Ok(()),
        };

        if new_score < 40.0 {
            if let ActiveModal::ChangeMasterKey(ref mut s) = app.active_modal {
                s.error = Some("Score Too Low: Your key scored < 40... you can do better".to_string());
            }
            return Ok(());
        }

        // Validate current key
        let test_mc = new_magic_crypt!(current_key, 256);
        let items = item_actions::find_all(Some(1))?;
        if let Some(first) = items.first() {
            if first.decrypt_contents(&test_mc).is_err() {
                if let ActiveModal::ChangeMasterKey(ref mut s) = app.active_modal {
                    s.error = Some("Current key is incorrect!".to_string());
                }
                return Ok(());
            }
        }

        // Re-encrypt all items
        let new_mc = new_magic_crypt!(new_key, 256);
        let mut all_items = item_actions::find_all(None)?;
        for item in all_items.iter_mut() {
            let decrypted = item.decrypt_contents(&test_mc)?;
            item.contents = Some(new_mc.encrypt_str_to_base64(decrypted));
            item_actions::update(item)?;
        }

        let mut mc_guard = APP_CORE.magic_crypt.lock().unwrap();
        *mc_guard = Some(new_mc);
        drop(mc_guard);

        app.active_modal = ActiveModal::Message {
            title: "Master Key Changed".to_string(),
            content: "Master key successfully updated. All notes re-encrypted.".to_string(),
            is_error: false,
        };
        app.load_notes()?;
    }

    Ok(())
}

fn handle_export_confirm_keys(app: &mut App, key: KeyEvent) -> Result<(), Box<dyn Error>> {
    match key.code {
        KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
            let project_dir = dirs::home_dir().unwrap().join(".senoru");
            let export_dir = project_dir.join("export");
            fs::create_dir_all(&export_dir)?;

            let mc_guard = APP_CORE.magic_crypt.lock().unwrap();
            let mc = mc_guard.as_ref().unwrap();

            let items = item_actions::find_all(None)?;
            let mut count = 0;
            for item in &items {
                let sanitized_title = item.title.replace(['/', '\\', '\0'], "_");
                let file_path = export_dir.join(sanitized_title);
                let content = item.decrypt_contents(mc)?;
                fs::write(file_path, content)?;
                count += 1;
            }

            app.active_modal = ActiveModal::Message {
                title: "Export Succeeded".to_string(),
                content: format!("Exported {} notes to: {}", count, export_dir.display()),
                is_error: false,
            };
        }
        KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
            app.active_modal = ActiveModal::None;
        }
        _ => {}
    }
    Ok(())
}

fn handle_import_file_keys(app: &mut App, key: KeyEvent) -> Result<(), Box<dyn Error>> {
    let mut import_target: Option<PathBuf> = None;
    if let ActiveModal::ImportFile(ref mut picker) = app.active_modal {
        match key.code {
            KeyCode::Esc => {
                app.active_modal = ActiveModal::None;
                return Ok(());
            }
            KeyCode::Up => {
                if picker.selected > 0 {
                    picker.selected -= 1;
                }
            }
            KeyCode::Down => {
                if !picker.entries.is_empty() && picker.selected + 1 < picker.entries.len() {
                    picker.selected += 1;
                }
            }
            KeyCode::Enter => {
                if let Some(entry) = picker.entries.get(picker.selected) {
                    if entry.is_dir {
                        picker.current_dir = entry.path.clone();
                        picker.selected = 0;
                        picker.refresh();
                    } else {
                        import_target = Some(entry.path.clone());
                    }
                }
            }
            _ => {}
        }
    }

    if let Some(file_path) = import_target {
        match fs::read_to_string(&file_path) {
            Ok(content) => {
                let title = file_path.file_name().unwrap_or_default().to_string_lossy().to_string();

                let mut new_item = models::NewItem::new(title.clone());
                let mc_guard = APP_CORE.magic_crypt.lock().unwrap();
                let mc = mc_guard.as_ref().unwrap();
                new_item.contents = Some(mc.encrypt_str_to_base64(content));
                drop(mc_guard);
                item_actions::insert(&new_item)?;

                app.active_modal = ActiveModal::Message {
                    title: "Import Succeeded".to_string(),
                    content: format!("Imported note '{}' from {}", title, file_path.display()),
                    is_error: false,
                };
                app.load_notes()?;
            }
            Err(e) => {
                app.active_modal = ActiveModal::Message {
                    title: "Import Failed".to_string(),
                    content: format!("Could not read file: {}", e),
                    is_error: true,
                };
            }
        }
    }

    Ok(())
}

// --- UI Rendering ---

fn ui(f: &mut Frame, app: &mut App) {
    match app.screen {
        Screen::Unlock => render_unlock_screen(f, app),
        Screen::Main => render_main_screen(f, app),
    }

    // Render active modal on top if present
    match &mut app.active_modal {
        ActiveModal::None => {}
        ActiveModal::NewNote { title } => render_input_modal(f, "New Note", "Enter note title:", title),
        ActiveModal::RenameNote { title } => render_input_modal(f, "Rename Note", "Enter new title:", title),
        ActiveModal::DeleteConfirm { title, .. } => render_delete_modal(f, title),
        ActiveModal::PasswordGenerator(state) => render_password_gen_modal(f, state),
        ActiveModal::ChangeMasterKey(state) => render_change_key_modal(f, state),
        ActiveModal::ExportConfirm => render_export_confirm_modal(f),
        ActiveModal::ImportFile(state) => render_file_picker_modal(f, state),
        ActiveModal::About => render_about_modal(f),
        ActiveModal::Message { title, content, is_error } => render_message_modal(f, title, content, *is_error),
    }
}

fn render_unlock_screen(f: &mut Frame, app: &App) {
    let area = centered_rect(50, 40, f.area());

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .title(" SENORU - Secure Notebook in Rust ")
        .title_alignment(Alignment::Center)
        .border_style(Style::default().fg(Color::Cyan));

    f.render_widget(Clear, area);
    f.render_widget(block, area);

    let inner = Layout::default()
        .direction(Direction::Vertical)
        .margin(2)
        .constraints([
            Constraint::Length(2), // Prompt
            Constraint::Length(3), // Password input
            Constraint::Length(2), // Quality Score
            Constraint::Length(2), // Error message
            Constraint::Min(1),    // Help hint
        ])
        .split(area);

    let prompt = Paragraph::new("Enter Master Password to unlock notebook:").style(Style::default().add_modifier(Modifier::BOLD));
    f.render_widget(prompt, inner[0]);

    let masked_pwd: String = "*".repeat(app.unlock_key.len());
    let input = Paragraph::new(masked_pwd).block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(Color::Yellow)),
    );
    f.render_widget(input, inner[1]);

    let score_span = Span::styled(
        format!("Quality Score: {:.0}/100", app.unlock_score),
        Style::default().fg(quality_color(app.unlock_score)).add_modifier(Modifier::BOLD),
    );
    f.render_widget(Paragraph::new(Line::from(score_span)), inner[2]);

    if let Some(err) = &app.unlock_error {
        let err_text = Paragraph::new(Span::styled(format!("Error: {}", err), Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)));
        f.render_widget(err_text, inner[3]);
    }

    let help = Paragraph::new("Press Enter to unlock | Esc or Ctrl+C to quit")
        .style(Style::default().fg(Color::DarkGray))
        .alignment(Alignment::Center);
    f.render_widget(help, inner[4]);
}

fn render_main_screen(f: &mut Frame, app: &mut App) {
    let main_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Header
            Constraint::Min(10),   // Content (Left list, Right editor)
            Constraint::Length(1), // Footer / Shortcuts
        ])
        .split(f.area());

    // 1. Header
    let status_str = if app.has_unsaved_changes { " [Unsaved changes] " } else { " [Saved] " };
    let status_color = if app.has_unsaved_changes { Color::Yellow } else { Color::Green };

    let note_info = if let Some(&idx) = app.filtered_indices.get(app.selected_index) {
        if let Some(n) = app.notes.get(idx) {
            format!(" | Selected: {} (Modified: {})", n.title, n.date_last_modified.format("%Y-%m-%d %H:%M"))
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let header_line = Line::from(vec![
        Span::styled(" SENORU ", Style::default().bg(Color::Cyan).fg(Color::Black).add_modifier(Modifier::BOLD)),
        Span::styled(format!(" Notes: {}{}", app.notes.len(), note_info), Style::default().fg(Color::White)),
        Span::styled(status_str, Style::default().fg(status_color).add_modifier(Modifier::BOLD)),
    ]);
    f.render_widget(Paragraph::new(header_line), main_layout[0]);

    // 2. Middle Body (Columns: Left for Search & List, Right for Editor)
    let body_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(32), Constraint::Percentage(68)])
        .split(main_layout[1]);

    // Left Column: Search Bar (Top) & Notes List (Bottom)
    let left_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(5)])
        .split(body_chunks[0]);

    // Search Bar
    let search_border_style = if app.active_pane == ActivePane::Search {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let search_widget = Paragraph::new(app.search_query.as_str()).block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(" Search (^F) ")
            .border_style(search_border_style),
    );
    f.render_widget(search_widget, left_chunks[0]);

    // Notes List
    let list_border_style = if app.active_pane == ActivePane::NotesList {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default().fg(Color::DarkGray)
    };

    let list_items: Vec<ListItem> = app
        .filtered_indices
        .iter()
        .enumerate()
        .map(|(display_idx, &note_idx)| {
            let note = &app.notes[note_idx];
            let is_selected = display_idx == app.selected_index;
            let style = if is_selected {
                Style::default().bg(Color::Blue).fg(Color::White).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            };
            ListItem::new(format!(" {} ", note.title)).style(style)
        })
        .collect();

    let list_title = format!(" Notes ({}) ", app.filtered_indices.len());
    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(list_title)
        .border_style(list_border_style);
    let inner_area = list_block.inner(left_chunks[1]);
    f.render_widget(list_block, left_chunks[1]);

    if inner_area.width > 0 && inner_area.height > 0 {
        let content_height = list_items.len() as u16;
        let visible_height = inner_area.height;
        let offset_y = app.notes_scroll_state.offset().y;

        if (app.selected_index as u16) < offset_y {
            app.notes_scroll_state.set_offset(Position {
                x: 0,
                y: app.selected_index as u16,
            });
        } else if (app.selected_index as u16) >= offset_y.saturating_add(visible_height) {
            app.notes_scroll_state.set_offset(Position {
                x: 0,
                y: (app.selected_index as u16).saturating_add(1).saturating_sub(visible_height),
            });
        }

        let mut scroll_view = ScrollView::new(Size::new(inner_area.width, content_height))
            .horizontal_scrollbar_visibility(ScrollbarVisibility::Never);
        scroll_view.render_widget(
            List::new(list_items),
            Rect::new(0, 0, inner_area.width, content_height),
        );
        f.render_stateful_widget(scroll_view, inner_area, &mut app.notes_scroll_state);
    }

    // Right Column: Editor
    let editor_border_style = if app.active_pane == ActivePane::Editor {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default().fg(Color::DarkGray)
    };

    let selected_title = app
        .filtered_indices
        .get(app.selected_index)
        .and_then(|&idx| app.notes.get(idx))
        .map(|n| format!(" Note: {} ", n.title))
        .unwrap_or_else(|| " Note Editor ".to_string());

    app.editor.set_block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .title(selected_title)
            .border_style(editor_border_style),
    );
    f.render_widget(&app.editor, body_chunks[1]);

    // 3. Footer / Shortcuts bar
    let footer_spans = vec![
        Span::styled("^N", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(":New "),
        Span::styled("^S", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(":Save "),
        Span::styled("^R", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(":Rename "),
        Span::styled("^D", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(":Delete "),
        Span::styled("Tab", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(":Switch "),
        Span::styled("^G", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(":GenPass "),
        Span::styled("^K", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(":ChangeKey "),
        Span::styled("^E", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(":Export "),
        Span::styled("^I", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(":Import "),
        Span::styled("^A", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(":About "),
        Span::styled("^Q", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(":Quit"),
    ];
    let footer = Paragraph::new(Line::from(footer_spans)).style(Style::default().bg(Color::DarkGray).fg(Color::White));
    f.render_widget(footer, main_layout[2]);
}

// --- Modals Rendering ---

fn render_input_modal(f: &mut Frame, title: &str, prompt: &str, input_val: &str) {
    let area = centered_rect(50, 25, f.area());
    f.render_widget(Clear, area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(format!(" {} ", title))
        .border_style(Style::default().fg(Color::Cyan));
    f.render_widget(block, area);

    let inner = Layout::default()
        .direction(Direction::Vertical)
        .margin(2)
        .constraints([Constraint::Length(2), Constraint::Length(3), Constraint::Min(1)])
        .split(area);

    f.render_widget(Paragraph::new(prompt), inner[0]);

    let input = Paragraph::new(input_val).block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(Color::Yellow)),
    );
    f.render_widget(input, inner[1]);

    let hint = Paragraph::new("Enter: Confirm | Esc: Cancel")
        .style(Style::default().fg(Color::DarkGray))
        .alignment(Alignment::Center);
    f.render_widget(hint, inner[2]);
}

fn render_delete_modal(f: &mut Frame, note_title: &str) {
    let area = centered_rect(45, 20, f.area());
    f.render_widget(Clear, area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(" Delete Note ")
        .border_style(Style::default().fg(Color::Red));
    f.render_widget(block, area);

    let inner = Layout::default()
        .direction(Direction::Vertical)
        .margin(2)
        .constraints([Constraint::Length(2), Constraint::Min(1)])
        .split(area);

    let text = Paragraph::new(format!("Are you sure you want to delete note '{}'?", note_title)).wrap(Wrap { trim: true });
    f.render_widget(text, inner[0]);

    let hint = Paragraph::new("Press Y or Enter to confirm | N or Esc to cancel")
        .style(Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD))
        .alignment(Alignment::Center);
    f.render_widget(hint, inner[1]);
}

fn render_password_gen_modal(f: &mut Frame, state: &PasswordGenState) {
    let area = centered_rect(65, 75, f.area());
    f.render_widget(Clear, area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(" Password Generator ")
        .border_style(Style::default().fg(Color::Magenta));
    f.render_widget(block, area);

    let inner = Layout::default()
        .direction(Direction::Vertical)
        .margin(2)
        .constraints([
            Constraint::Length(1), // Checkbox: numbers
            Constraint::Length(1), // Checkbox: uppercase
            Constraint::Length(1), // Checkbox: symbols
            Constraint::Length(1), // Length selector
            Constraint::Length(1), // Count selector
            Constraint::Length(3), // Generate button
            Constraint::Min(6),    // Generated passwords list
            Constraint::Length(1), // Shortcuts help
        ])
        .split(area);

    let opt_style = |idx: usize| {
        if state.focus == idx {
            Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::White)
        }
    };

    // 0. Numbers
    let num_mark = if state.include_numbers { "[x]" } else { "[ ]" };
    f.render_widget(Paragraph::new(format!("{} Include Numbers (0-9)", num_mark)).style(opt_style(0)), inner[0]);

    // 1. Uppercase
    let upper_mark = if state.include_uppercase { "[x]" } else { "[ ]" };
    f.render_widget(Paragraph::new(format!("{} Include Uppercase (A-Z)", upper_mark)).style(opt_style(1)), inner[1]);

    // 2. Symbols
    let sym_mark = if state.include_symbols { "[x]" } else { "[ ]" };
    f.render_widget(Paragraph::new(format!("{} Include Symbols (!@#...)", sym_mark)).style(opt_style(2)), inner[2]);

    // 3. Length
    f.render_widget(Paragraph::new(format!("Length: < {} > (Left/Right to change)", state.length)).style(opt_style(3)), inner[3]);

    // 4. Count
    f.render_widget(Paragraph::new(format!("Count:  < {} > (Left/Right to change)", state.count)).style(opt_style(4)), inner[4]);

    // 5. Generate button
    let btn_style = if state.focus == 5 {
        Style::default().bg(Color::Magenta).fg(Color::Black).add_modifier(Modifier::BOLD)
    } else {
        Style::default().bg(Color::DarkGray).fg(Color::White)
    };
    let gen_btn = Paragraph::new(" [ Generate Passwords (Press Enter or R) ] ")
        .alignment(Alignment::Center)
        .block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded))
        .style(btn_style);
    f.render_widget(gen_btn, inner[5]);

    // 6. Generated passwords
    let items: Vec<ListItem> = state
        .generated
        .iter()
        .map(|(pwd, score)| {
            let line = Line::from(vec![
                Span::styled(format!("{:<32}", pwd), Style::default().add_modifier(Modifier::BOLD)),
                Span::styled(format!(" Quality: {:>3.0}/100", score), Style::default().fg(quality_color(*score))),
            ]);
            ListItem::new(line)
        })
        .collect();

    let list = List::new(items).block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(" Generated Passwords "));
    f.render_widget(list, inner[6]);

    // 7. Help
    let help = Paragraph::new("Tab/Down: Navigate | Space/Enter: Toggle | Esc: Close")
        .style(Style::default().fg(Color::DarkGray))
        .alignment(Alignment::Center);
    f.render_widget(help, inner[7]);
}

fn render_change_key_modal(f: &mut Frame, state: &ChangeKeyState) {
    let area = centered_rect(55, 50, f.area());
    f.render_widget(Clear, area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(" Change Master Key ")
        .border_style(Style::default().fg(Color::Yellow));
    f.render_widget(block, area);

    let inner = Layout::default()
        .direction(Direction::Vertical)
        .margin(2)
        .constraints([
            Constraint::Length(1), // Current key label
            Constraint::Length(3), // Current key input
            Constraint::Length(1), // Current key quality
            Constraint::Length(1), // New key label
            Constraint::Length(3), // New key input
            Constraint::Length(1), // New key quality
            Constraint::Length(2), // Error message
            Constraint::Min(1),    // Help hint
        ])
        .split(area);

    let cur_border = if state.focus == 0 {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let new_border = if state.focus == 1 {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default().fg(Color::DarkGray)
    };

    f.render_widget(Paragraph::new("Current Master Key:"), inner[0]);

    let cur_masked: String = "*".repeat(state.current_key.len());
    f.render_widget(
        Paragraph::new(cur_masked).block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(cur_border)),
        inner[1],
    );

    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!("Quality Score: {:.0}/100", state.current_score),
            Style::default().fg(quality_color(state.current_score)),
        ))),
        inner[2],
    );

    f.render_widget(Paragraph::new("New Master Key (Quality must be >= 40):"), inner[3]);

    let new_masked: String = "*".repeat(state.new_key.len());
    f.render_widget(
        Paragraph::new(new_masked).block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(new_border)),
        inner[4],
    );

    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!("Quality Score: {:.0}/100", state.new_score),
            Style::default().fg(quality_color(state.new_score)),
        ))),
        inner[5],
    );

    if let Some(err) = &state.error {
        f.render_widget(Paragraph::new(Span::styled(err.as_str(), Style::default().fg(Color::Red))), inner[6]);
    }

    let help = Paragraph::new("Tab: Switch field | Enter: Submit | Esc: Cancel")
        .style(Style::default().fg(Color::DarkGray))
        .alignment(Alignment::Center);
    f.render_widget(help, inner[7]);
}

fn render_export_confirm_modal(f: &mut Frame) {
    let area = centered_rect(50, 25, f.area());
    f.render_widget(Clear, area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(" Export Notes ")
        .border_style(Style::default().fg(Color::Cyan));
    f.render_widget(block, area);

    let inner = Layout::default()
        .direction(Direction::Vertical)
        .margin(2)
        .constraints([Constraint::Length(3), Constraint::Min(1)])
        .split(area);

    let text = Paragraph::new("Export all decrypted notes to '~/.senoru/export/'?\nExisting files with the same name will be overwritten.").wrap(Wrap { trim: true });
    f.render_widget(text, inner[0]);

    let hint = Paragraph::new("Press Y or Enter to confirm | N or Esc to cancel")
        .style(Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD))
        .alignment(Alignment::Center);
    f.render_widget(hint, inner[1]);
}

fn render_file_picker_modal(f: &mut Frame, state: &FilePickerState) {
    let area = centered_rect(70, 70, f.area());
    f.render_widget(Clear, area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(" Import Note (File Picker) ")
        .border_style(Style::default().fg(Color::Green));
    f.render_widget(block, area);

    let inner = Layout::default()
        .direction(Direction::Vertical)
        .margin(2)
        .constraints([
            Constraint::Length(2), // Current directory path
            Constraint::Min(5),    // Directory contents list
            Constraint::Length(1), // Help / controls
        ])
        .split(area);

    let path_label = Paragraph::new(format!("Current Directory: {}", state.current_dir.display())).style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD));
    f.render_widget(path_label, inner[0]);

    let items: Vec<ListItem> = state
        .entries
        .iter()
        .enumerate()
        .map(|(idx, entry)| {
            let is_selected = idx == state.selected;
            let (icon, color) = if entry.is_dir { ("[DIR]  ", Color::Cyan) } else { ("[FILE] ", Color::White) };

            let style = if is_selected {
                Style::default().bg(Color::Blue).fg(Color::White).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(color)
            };

            ListItem::new(format!("{}{}", icon, entry.name)).style(style)
        })
        .collect();

    let list = List::new(items).block(Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(" Files & Folders "));
    f.render_widget(list, inner[1]);

    let help = Paragraph::new("Up/Down: Navigate | Enter: Open Directory / Import File | Esc: Cancel")
        .style(Style::default().fg(Color::DarkGray))
        .alignment(Alignment::Center);
    f.render_widget(help, inner[2]);
}

fn render_about_modal(f: &mut Frame) {
    let area = centered_rect(50, 40, f.area());
    f.render_widget(Clear, area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(" About SENORU ")
        .border_style(Style::default().fg(Color::Cyan));
    f.render_widget(block, area);

    let inner = Layout::default()
        .direction(Direction::Vertical)
        .margin(2)
        .constraints([Constraint::Min(5), Constraint::Length(1)])
        .split(area);

    let about_text = vec![
        Line::from(Span::styled("SENORU v0.2.0", Style::default().add_modifier(Modifier::BOLD).fg(Color::Yellow))),
        Line::from("Simple Secure Notebook in Rust"),
        Line::from(""),
        Line::from("Powered by:"),
        Line::from("  * Ratatui & Crossterm (Terminal UI)"),
        Line::from("  * Diesel & SQLite (Encrypted local storage)"),
        Line::from("  * Magic-Crypt (AES-256 encryption)"),
        Line::from("  * Passwords (Analysis, scoring & generator)"),
        Line::from(""),
        Line::from("Author: Jason Reilly <jdr0887@gmail.com>"),
    ];

    f.render_widget(Paragraph::new(about_text), inner[0]);

    let hint = Paragraph::new("Press Enter or Esc to close")
        .style(Style::default().fg(Color::DarkGray))
        .alignment(Alignment::Center);
    f.render_widget(hint, inner[1]);
}

fn render_message_modal(f: &mut Frame, title: &str, content: &str, is_error: bool) {
    let area = centered_rect(50, 25, f.area());
    f.render_widget(Clear, area);

    let border_color = if is_error { Color::Red } else { Color::Green };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(format!(" {} ", title))
        .border_style(Style::default().fg(border_color));
    f.render_widget(block, area);

    let inner = Layout::default()
        .direction(Direction::Vertical)
        .margin(2)
        .constraints([Constraint::Min(2), Constraint::Length(1)])
        .split(area);

    f.render_widget(Paragraph::new(content).wrap(Wrap { trim: true }), inner[0]);

    let hint = Paragraph::new("Press Enter or Esc to dismiss")
        .style(Style::default().fg(Color::DarkGray))
        .alignment(Alignment::Center);
    f.render_widget(hint, inner[1]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_password_generator() {
        let mut gen = PasswordGenState::new();
        gen.length = 20;
        gen.count = 3;
        gen.generate();
        assert_eq!(gen.generated.len(), 3);
        for (pwd, score) in &gen.generated {
            assert_eq!(pwd.len(), 20);
            assert!(*score >= 0.0 && *score <= 100.0);
        }
    }

    #[test]
    fn test_quality_color_ranges() {
        assert_eq!(quality_color(30.0), Color::Red);
        assert_eq!(quality_color(55.0), Color::Yellow);
        assert_eq!(quality_color(85.0), Color::Green);
    }

    #[test]
    fn test_note_filtering() {
        let mut app = App::new();
        let now = chrono::Utc::now().naive_utc();
        app.notes = vec![
            models::Item {
                id: 1,
                title: "Rust Notes".to_string(),
                contents: None,
                date_added: now,
                date_last_modified: now,
            },
            models::Item {
                id: 2,
                title: "Groceries".to_string(),
                contents: None,
                date_added: now,
                date_last_modified: now,
            },
            models::Item {
                id: 3,
                title: "Work Todo".to_string(),
                contents: None,
                date_added: now,
                date_last_modified: now,
            },
        ];

        // Empty filter should include all
        app.search_query = "".to_string();
        app.apply_filter();
        assert_eq!(app.filtered_indices.len(), 3);

        // Search "rust" (case-insensitive)
        app.search_query = "rust".to_string();
        app.apply_filter();
        assert_eq!(app.filtered_indices, vec![0]);

        // Search "work"
        app.search_query = "work".to_string();
        app.apply_filter();
        assert_eq!(app.filtered_indices, vec![2]);
    }

    #[test]
    fn test_note_encryption_decryption() {
        let mc = new_magic_crypt!("my_secret_master_password_123", 256);
        let secret_text = "This is a confidential note.";
        let encrypted_base64 = mc.encrypt_str_to_base64(secret_text);

        let now = chrono::Utc::now().naive_utc();
        let item = models::Item {
            id: 10,
            title: "Confidential".to_string(),
            contents: Some(encrypted_base64),
            date_added: now,
            date_last_modified: now,
        };

        let decrypted = item.decrypt_contents(&mc).expect("decryption failed");
        assert_eq!(decrypted, secret_text);

        // Wrong password should fail
        let wrong_mc = new_magic_crypt!("wrong_password", 256);
        assert!(item.decrypt_contents(&wrong_mc).is_err());
    }

    #[test]
    fn test_load_selected_note_into_editor_with_magic_crypt() {
        let mc = new_magic_crypt!("test_pass", 256);
        let secret = "Hello from decrypted note!";
        {
            let mut guard = APP_CORE.magic_crypt.lock().unwrap();
            *guard = Some(mc.clone());
        }

        let now = chrono::Utc::now().naive_utc();
        let mut app = App::new();
        app.notes = vec![models::Item {
            id: 1,
            title: "Test Note".to_string(),
            contents: Some(mc.encrypt_str_to_base64(secret)),
            date_added: now,
            date_last_modified: now,
        }];
        app.filtered_indices = vec![0];
        app.selected_index = 0;

        app.load_selected_note_into_editor();
        assert_eq!(app.editor.lines(), &[secret]);

        // Clean up
        let mut guard = APP_CORE.magic_crypt.lock().unwrap();
        *guard = None;
    }

    #[test]
    fn test_notes_list_scrolling() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.screen = Screen::Main;
        let now = chrono::Utc::now().naive_utc();
        for i in 0..50 {
            app.notes.push(models::Item {
                id: i,
                title: format!("Note {:02}", i),
                contents: None,
                date_added: now,
                date_last_modified: now,
            });
        }
        app.apply_filter();
        assert_eq!(app.filtered_indices.len(), 50);

        // Initially at index 0, scroll offset is 0
        terminal.draw(|f| ui(f, &mut app)).unwrap();
        assert_eq!(app.notes_scroll_state.offset().y, 0);

        // Move selection down past the visible height
        app.selected_index = 25;
        terminal.draw(|f| ui(f, &mut app)).unwrap();
        assert!(app.notes_scroll_state.offset().y > 0);

        // Move selection back to 0
        app.selected_index = 0;
        terminal.draw(|f| ui(f, &mut app)).unwrap();
        assert_eq!(app.notes_scroll_state.offset().y, 0);
    }

    #[test]
    fn test_notes_navigation_keys() {
        let mut app = App::new();
        app.screen = Screen::Main;
        app.active_pane = ActivePane::NotesList;
        let now = chrono::Utc::now().naive_utc();
        for i in 0..30 {
            app.notes.push(models::Item {
                id: i,
                title: format!("Note {:02}", i),
                contents: None,
                date_added: now,
                date_last_modified: now,
            });
        }
        app.apply_filter();

        // Down
        handle_key_event(&mut app, KeyEvent::from(KeyCode::Down)).unwrap();
        assert_eq!(app.selected_index, 1);

        // PageDown
        handle_key_event(&mut app, KeyEvent::from(KeyCode::PageDown)).unwrap();
        assert_eq!(app.selected_index, 11);

        // End
        handle_key_event(&mut app, KeyEvent::from(KeyCode::End)).unwrap();
        assert_eq!(app.selected_index, 29);

        // PageUp
        handle_key_event(&mut app, KeyEvent::from(KeyCode::PageUp)).unwrap();
        assert_eq!(app.selected_index, 19);

        // Home
        handle_key_event(&mut app, KeyEvent::from(KeyCode::Home)).unwrap();
        assert_eq!(app.selected_index, 0);

        // Up
        handle_key_event(&mut app, KeyEvent::from(KeyCode::Up)).unwrap();
        assert_eq!(app.selected_index, 0);
    }
}
