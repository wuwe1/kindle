//! Kindle Oasis 3（i.MX7D，EPDC "Zelda" 平台）上直接控制屏幕和输入的最小库。

pub mod fb;
pub mod image;
pub mod input;
pub mod mxcfb;
pub mod session;
pub mod text;

pub use fb::{Framebuffer, Rotation, BLACK, WHITE};
pub use mxcfb::{Rect, UpdateMode, Waveform};
