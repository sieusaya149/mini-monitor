//! A tiny always-on-top window with the load of the machine and its five heaviest processes.
#![windows_subsystem = "windows"]

mod autostart;
mod sample;
mod settings;
mod view;
mod window;

fn main() {
    window::run();
}
