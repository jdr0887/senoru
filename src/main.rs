#[macro_use]
extern crate diesel;
#[macro_use]
extern crate diesel_migrations;
#[macro_use]
extern crate lazy_static;
#[macro_use]
extern crate log;
#[macro_use]
extern crate magic_crypt;

use clap::Parser;
use std::env;
use std::error::Error;
use std::path;
use std::sync::{Arc, Mutex};

mod db;
mod item_actions;
mod models;
mod schema;
mod tui;

pub struct AppCore {
    pub magic_crypt: Arc<Mutex<Option<magic_crypt::MagicCrypt256>>>,
}

lazy_static! {
    pub static ref APP_CORE: AppCore = AppCore {
        magic_crypt: Arc::new(Mutex::new(None))
    };
}

#[derive(Parser, PartialEq, Debug)]
#[clap(author, version, about, long_about = None)]
struct Options {
    #[clap(short, long)]
    database: Option<path::PathBuf>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let options = Options::parse();

    let db_path = match options.database {
        Some(p) => p,
        None => {
            let project_dir = dirs::home_dir().unwrap().join(".senoru");
            if !project_dir.as_path().exists() {
                std::fs::create_dir_all(&project_dir).ok();
            }
            project_dir.join("senoru.db")
        }
    };
    unsafe {
        env::set_var("SENORU_DB", db_path.as_os_str());
    }

    db::init_db().expect("failed to initialize the db");

    let mut terminal = ratatui::init();
    let result = tui::run(&mut terminal);
    ratatui::restore();

    result
}
