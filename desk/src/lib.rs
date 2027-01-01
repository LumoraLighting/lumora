//! Lumora desk: programming, show files and the control page. The light itself
//! comes from `lumora-engine`, which runs as a program of its own.

// The state for the control page is one large `json!`.
#![recursion_limit = "256"]
#![forbid(unsafe_code)]

pub mod actions;
pub mod aim;
pub mod apps;
pub mod artnet_time;
pub mod autosave;
pub mod beat;
pub mod calendar;
pub mod canvas;
pub mod clock;
pub mod colour;
pub mod colour_import;
pub mod colour_library;
pub mod controls;
mod delegation;
pub mod earlier;
pub mod editor;
pub mod families;
pub mod folders;
pub mod follow;
pub mod gdtf;
pub mod gels;
pub mod hands;
pub mod history;
pub mod ics;
pub mod keys;
pub mod locks;
pub mod ltc;
pub mod macros;
pub mod masters;
pub mod match_selection;
pub mod mcp;
pub mod midi;
pub mod mix;
pub mod msc;
pub mod mtc;
pub mod mvr;
pub mod news;
pub mod objects;
pub mod osc;
pub mod outside;
pub mod outside_link;
pub mod package;
pub mod plugins;
pub mod runner;
pub mod selection;
pub mod sending;
pub mod show;
pub mod snapshots;
pub mod songs;
pub mod sound;
pub mod spectra;
pub mod spectrum_csv;
pub mod start;
pub mod sun;
pub mod timecode;
pub mod timeline;
pub mod track;
pub mod tracks;
pub mod trash;
pub mod typical;
pub mod users;
pub mod web;
pub mod when;
pub mod why;

pub mod words;

pub mod palettes;

pub mod recipes;
