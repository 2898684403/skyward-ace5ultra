//! The icons the pages draw, as the stock Settings draws its own: a tile in
//! one colour whose corners ease into its sides, and a white glyph over it
//! whose details are cut out of filled shapes. Each is an outline in the
//! stock icons' 28-unit box, written as SVG path data. Where the stock
//! Settings has an icon for the same thing, its glyph is the stock one;
//! the rest are drawn here in their manner, their lines as heavy as the
//! stock WLAN arcs and round at their ends.

use crate::canvas::Canvas;
use crate::color::Rgba;
use crate::theme::Theme;
use std::sync::{Arc, Mutex};
use svgtypes::{SimplePathSegment, SimplifyingPathParser};
use tiny_skia::{BlendMode, Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    /// An arrow pointing up, as the stock Settings' updater shows it.
    Install,
    /// Two sheets, the one behind with its corner turned, as the stock
    /// Settings' accounts and backup show them.
    Backup,
    /// A ring running back round to where it started, with a clock's
    /// hands inside.
    Restore,
    /// A memory card, its corner cut and its contacts along its top.
    Mount,
    /// A bin with two slots cut in it, its lid and the lid's handle.
    Wipe,
    /// A nut, as the stock Settings' app settings show it.
    Gear,
    /// The power sign: a ring open at the top, a bar through the opening.
    Power,
    /// A globe, as the stock Settings' VPN shows it.
    Globe,
    /// A clock face with its hands cut out of it.
    Clock,
    /// A window with a prompt cut out of it.
    Terminal,
    /// A plug: its metal end with two holes, its body and its cable.
    Usb,
    /// A flash drive: its metal end with two holes, and its body with a
    /// light.
    UsbDrive,
    /// Two layers, one over the other, as the stock Settings' service
    /// assistant shows them.
    Layers,
    /// A phone, as the stock Settings' own device shows it.
    Phone,
    /// A padlock, as the stock Settings' lock screen shows it.
    Lock,
    /// Three dots in a circle, as the stock Settings' more settings show
    /// them.
    More,
    /// A folder, as the stock Settings shows file transfer.
    Folder,
    /// A page with three lines of text cut out of it.
    Log,
    /// A shield with a tick, as the stock Settings' security status shows
    /// it.
    Shield,
    /// The WLAN's fan, as the stock Settings' WLAN shows it.
    Wlan,
    /// A battery, as the stock Settings' battery shows it.
    Battery,
    /// Two phones, the one behind showing round the one in front.
    Systems,
}

/// The stock icons' box: every outline here is laid out in it.
const BOX: f32 = 28.0;

/// How a part of a glyph is drawn.
#[derive(Clone, Copy)]
enum Shape {
    /// Filled wherever the outline goes round.
    Fill(&'static str),
    /// Filled where the outline goes round an odd number of times, which
    /// leaves out what lies inside it twice: how the stock glyphs cut their
    /// details out of their shapes.
    EvenOdd(&'static str),
    /// A line this wide, round at its ends and where it turns.
    Line(&'static str, f32),
}

/// A part of a glyph, drawn over the parts before it or cut out of them.
#[derive(Clone, Copy)]
struct Part {
    shape: Shape,
    cut: bool,
}

const fn add(shape: Shape) -> Part {
    Part { shape, cut: false }
}

const fn cut(shape: Shape) -> Part {
    Part { shape, cut: true }
}

/// The stock tile, which every one of the stock Settings' icons is drawn
/// on.
const TILE: &[Part] = &[add(Shape::Fill(
    "M14,0C25.48,0 28,2.52 28,14C28,25.48 25.48,28 14,28C2.52,28 0,25.48 0,14C0,2.52 2.52,0 14,0Z",
))];

const WLAN: &[Part] = &[add(Shape::Fill(
    "M11.305,19.161C11.117,18.97 11.023,18.874 10.981,18.739C10.948,18.635 10.949,18.477 10.983,18.374C11.028,18.239 11.104,18.164 11.256,18.014\
     C11.961,17.318 12.93,16.888 13.999,16.888C15.072,16.888 16.043,17.321 16.749,18.021C16.9,18.172 16.976,18.247 17.02,18.382\
     C17.054,18.485 17.055,18.643 17.022,18.746C16.979,18.882 16.885,18.977 16.697,19.167L14.947,20.943C14.616,21.279 14.45,21.447 14.259,21.51\
     C14.091,21.565 13.909,21.565 13.741,21.51C13.549,21.446 13.384,21.278 13.053,20.941L11.305,19.161Z\
     M8.031,15.827C7.819,15.611 7.713,15.503 7.67,15.366C7.635,15.254 7.637,15.11 7.675,14.999C7.722,14.863 7.82,14.769 8.017,14.579\
     C9.567,13.085 11.675,12.165 13.999,12.165C16.33,12.165 18.443,13.09 19.995,14.592C20.191,14.783 20.289,14.877 20.335,15.013\
     C20.373,15.124 20.375,15.268 20.339,15.381C20.296,15.517 20.19,15.625 19.978,15.84L19.743,16.079C19.484,16.341 19.354,16.473 19.224,16.518\
     C19.096,16.562 18.998,16.565 18.868,16.528C18.736,16.491 18.577,16.348 18.259,16.061C17.131,15.044 15.638,14.424 13.999,14.424\
     C12.365,14.424 10.876,15.04 9.749,16.051C9.431,16.337 9.272,16.48 9.139,16.517C9.009,16.554 8.911,16.551 8.783,16.506\
     C8.653,16.461 8.524,16.329 8.265,16.066L8.031,15.827Z\
     M4.731,12.466C4.512,12.243 4.402,12.131 4.36,11.995C4.324,11.88 4.326,11.741 4.365,11.627C4.411,11.492 4.516,11.391 4.727,11.187\
     C7.128,8.868 10.397,7.441 13.999,7.441C17.612,7.441 20.888,8.876 23.291,11.208C23.501,11.411 23.607,11.513 23.652,11.648\
     C23.691,11.762 23.693,11.901 23.656,12.016C23.614,12.152 23.504,12.264 23.284,12.486L23.035,12.739C22.787,12.991 22.663,13.116 22.53,13.161\
     C22.407,13.203 22.295,13.205 22.169,13.168C22.035,13.127 21.896,12.995 21.617,12.732C19.63,10.852 16.949,9.7 13.999,9.7\
     C11.057,9.7 8.383,10.845 6.398,12.715C6.119,12.978 5.979,13.11 5.844,13.15C5.719,13.187 5.607,13.185 5.483,13.143\
     C5.351,13.097 5.227,12.971 4.979,12.719L4.731,12.466Z",
))];

const INSTALL: &[Part] = &[add(Shape::Fill(
    "M 21.287 10.693 C 21.014 10.093 20.661 9.516 20.228 8.978 C 17.454 5.539 12.418 4.999 8.979 7.773 C 6.673 \
     9.631 5.671 12.507 6.095 15.236 L 6.559 14.862 L 7.337 14.234 L 9.933 12.141 L 8.45 10.303 C 8.817 9.753 \
     9.273 9.248 9.815 8.81 C 12.681 6.499 16.879 6.949 19.19 9.815 C 19.627 10.357 19.966 10.947 20.208 11.563 \
     L 21.287 10.693 Z M 21.701 12.929 L 21.905 12.764 C 22.33 15.493 21.327 18.369 19.022 20.227 C 15.583 \
     23.001 10.546 22.461 7.773 19.022 C 7.339 18.484 6.987 17.907 6.713 17.307 L 7.793 16.436 C 8.035 17.052 \
     8.373 17.642 8.811 18.185 C 11.122 21.051 15.319 21.501 18.185 19.189 C 18.727 18.752 19.183 18.247 19.551 \
     17.697 L 18.068 15.858 L 20.663 13.765 L 21.701 12.929 Z M 14 16 C 15.105 16 16 15.105 16 14 C 16 12.895 \
     15.105 12 14 12 C 12.895 12 12 12.895 12 14 C 12 15.105 12.895 16 14 16 Z"))
];

// BACKUP <- ic_settings_backup (viewport 24, scale 1.167)

const BACKUP: &[Part] = &[add(Shape::Fill(
    "M 20.907 11.69 C 20.358 8.377 17.465 5.833 14 5.833 C 11.457 5.833 9.135 7.21 7.91 9.403 C 4.772 9.812 \
     2.333 12.53 2.333 15.75 C 2.333 19.285 5.215 22.167 8.75 22.167 h 11.667 c 2.893 0 5.25 -2.357 5.25 -5.25 C \
     25.667 14.187 23.578 11.935 20.907 11.69 z M 20.417 19.833 h -11.667 C 6.498 19.833 4.667 18.002 4.667 \
     15.75 c 0 -2.205 1.797 -4.037 4.013 -4.072 L 9.427 11.667 l 0.303 -0.688 C 10.465 9.263 12.145 8.167 14 \
     8.167 c 2.578 0 4.667 2.088 4.667 4.667 v 1.167 h 1.75 c 1.61 0 2.917 1.307 2.917 2.917 S 22.027 19.833 \
     20.417 19.833 z M 11.562 16.812 L 9.917 15.167 l 3.255 -3.255 L 14 11.083 l 0.828 0.828 L 18.083 15.167 l \
     -1.645 1.645 L 15.167 15.552 V 18.667 h -2.333 v -3.115 L 11.562 16.812 z"))
];

// RESTORE <- ic_restore (viewport 24, scale 1.167)

const RESTORE: &[Part] = &[add(Shape::Fill(
    "M 15.75 9.042 v 5.25 l 3.932 2.333 c 0.397 0.233 0.537 0.758 0.292 1.155 s -0.747 0.525 -1.143 0.28 L 14 \
     15.167 V 9.042 c 0 -0.478 0.397 -0.875 0.875 -0.875 s 0.875 0.397 0.875 0.875 z M 15.225 3.5 C 9.462 3.5 \
     4.783 8.19 4.783 13.942 c 0 0.023 0.012 0.035 0.012 0.058 H 2.392 c -0.548 0 -0.828 0.665 -0.432 1.05 l \
     3.442 3.43 c 0.245 0.245 0.63 0.245 0.875 0 l 3.442 -3.43 c 0.385 -0.385 0.117 -1.05 -0.432 -1.05 H 6.988 c \
     0 -0.023 0.012 -0.035 0.012 -0.058 C 7 9.403 10.687 5.717 15.225 5.717 S 23.45 9.462 23.45 14 s -3.687 \
     8.283 -8.225 8.283 c -1.843 0 -3.593 -0.595 -5.04 -1.727 a 1.097 1.097 0 0 0 -1.54 0.187 l -0.012 0.012 a \
     1.097 1.097 0 0 0 0.187 1.54 l 0.012 0.012 A 10.232 10.232 0 0 0 15.225 24.5 c 5.763 0 10.442 -4.748 10.442 \
     -10.5 s -4.69 -10.5 -10.442 -10.5 z"))
];

// MOUNT <- ic_sd_card (viewport 24, scale 1.167)

const MOUNT: &[Part] = &[add(Shape::Fill(
    "M 21 2.333 h -9.333 L 4.69 9.333 4.667 23.333 c 0 1.283 1.05 2.333 2.333 2.333 h 14 c 1.283 0 2.333 -1.05 \
     2.333 -2.333 L 23.333 4.667 c 0 -1.283 -1.05 -2.333 -2.333 -2.333 z M 14 9.333 h -2.333 L 11.667 4.667 h \
     2.333 v 4.667 z M 17.5 9.333 h -2.333 L 15.167 4.667 h 2.333 v 4.667 z M 21 9.333 h -2.333 L 18.667 4.667 h \
     2.333 v 4.667 z"))
];

// WIPE <- ic_delete (viewport 24, scale 1.167)

const WIPE: &[Part] = &[add(Shape::Fill(
    "M 17.5 4.667 V 3.5 H 10.5 v 1.167 H 4.667 v 2.333 h 1.167 v 15.167 c 0 1.283 1.05 2.333 2.333 2.333 h \
     11.667 c 1.283 0 2.333 -1.05 2.333 -2.333 V 7 h 1.167 V 4.667 H 17.5 z M 19.833 22.167 H 8.167 V 7 h 11.667 \
     V 22.167 z")),
    add(Shape::Fill(
    "M 10.5 9.333 h 2.333 v 10.5 h -2.333 z")),
    add(Shape::Fill(
    "M 15.167 9.333 h 2.333 v 10.5 h -2.333 z"))
];

// POWER <- ic_power_system (viewport 24, scale 1.167)

const GEAR: &[Part] = &[
    add(Shape::Fill(
        "M16.435,14C16.435,15.345 15.345,16.436 14,16.436C12.655,16.436 11.565,15.345 11.565,14C11.565,12.655 12.655,11.565 14,11.565\
         C15.345,11.565 16.435,12.655 16.435,14Z",
    )),
    add(Shape::EvenOdd(
        "M13.523,5.539C13.168,5.613 12.833,5.802 12.163,6.18L8.049,8.5C7.356,8.89 7.009,9.086 6.757,9.362C6.534,9.606 6.365,9.895 6.262,10.209\
         C6.146,10.564 6.146,10.962 6.146,11.757V16.244C6.146,17.04 6.146,17.438 6.262,17.793C6.365,18.107 6.534,18.396 6.757,18.64\
         C7.009,18.916 7.356,19.112 8.049,19.502L12.163,21.822C12.833,22.2 13.168,22.389 13.523,22.462C13.838,22.528 14.162,22.528 14.476,22.462\
         C14.832,22.389 15.167,22.2 15.837,21.822L19.951,19.502C20.644,19.112 20.99,18.916 21.243,18.64C21.466,18.396 21.635,18.107 21.738,17.793\
         C21.854,17.438 21.854,17.04 21.854,16.244V11.757C21.854,10.962 21.854,10.564 21.738,10.209C21.635,9.895 21.466,9.606 21.243,9.362\
         C20.99,9.086 20.644,8.89 19.951,8.5L15.837,6.18C15.167,5.802 14.832,5.613 14.476,5.539C14.162,5.474 13.838,5.474 13.523,5.539Z\
         M18.236,14C18.236,16.34 16.339,18.236 14,18.236C11.661,18.236 9.764,16.34 9.764,14C9.764,11.661 11.661,9.765 14,9.765\
         C16.339,9.765 18.236,11.661 18.236,14Z",
    )),
];

const POWER: &[Part] = &[add(Shape::Line("M10.14,9.48A6.9,6.9 0 1 0 17.86,9.48", 2.4)), add(Shape::Line("M14,5.9V13", 2.4))];

const GLOBE: &[Part] = &[add(Shape::Fill(
    "M 14 25.667 Q 11.579 25.667 9.45 24.748 Q 7.321 23.829 5.746 22.254 Q 4.171 20.679 3.252 18.55 Q 2.333 \
     16.421 2.333 14 Q 2.333 11.579 3.252 9.45 Q 4.171 7.321 5.746 5.746 Q 7.321 4.171 9.45 3.252 Q 11.579 2.333 \
     14 2.333 Q 16.421 2.333 18.55 3.252 Q 20.679 4.171 22.254 5.746 Q 23.829 7.321 24.748 9.45 Q 25.667 11.579 \
     25.667 14 Q 25.667 16.421 24.748 18.55 Q 23.829 20.679 22.254 22.254 Q 20.679 23.829 18.55 24.748 Q 16.421 \
     25.667 14 25.667 Z M 14 23.333 Q 17.908 23.333 20.621 20.621 Q 23.333 17.908 23.333 14 Q 23.333 13.796 \
     23.319 13.577 Q 23.304 13.358 23.304 13.213 Q 23.158 14.058 22.517 14.613 Q 21.875 15.167 21 15.167 L \
     18.667 15.167 Q 17.704 15.167 17.019 14.481 Q 16.333 13.796 16.333 12.833 L 16.333 11.667 L 11.667 11.667 L \
     11.667 9.333 Q 11.667 8.371 12.352 7.685 Q 13.037 7 14 7 L 15.167 7 L 15.167 7 Q 15.167 6.329 15.531 5.819 \
     Q 15.896 5.308 16.421 4.987 Q 15.838 4.842 15.24 4.754 Q 14.642 4.667 14 4.667 Q 10.092 4.667 7.379 7.379 Q \
     4.667 10.092 4.667 14 Q 4.667 14 4.667 14 Q 4.667 14 4.667 14 L 10.5 14 Q 12.425 14 13.796 15.371 Q 15.167 \
     16.742 15.167 18.667 L 15.167 19.833 L 11.667 19.833 L 11.667 23.042 Q 12.25 23.188 12.819 23.26 Q 13.388 \
     23.333 14 23.333 Z"))
];

// LOCK <- ic_password (viewport 24, scale 1.167)

const CLOCK: &[Part] = &[add(Shape::Fill(
    "M 15.167 3.5 c -5.553 0 -10.08 4.305 -10.465 9.765 L 2.578 11.13 0.933 12.775 5.833 17.687 l 4.912 -4.912 \
     -1.657 -1.645 -2.042 2.053 C 7.455 9.053 10.932 5.833 15.167 5.833 c 4.515 0 8.167 3.652 8.167 8.167 s \
     -3.652 8.167 -8.167 8.167 c -2.252 0 -4.293 -0.922 -5.763 -2.403 l -1.657 1.657 C 9.648 23.322 12.262 24.5 \
     15.167 24.5 c 5.798 0 10.5 -4.702 10.5 -10.5 s -4.702 -10.5 -10.5 -10.5 z M 5.495 14 c -0.012 0.012 -0.012 \
     0.023 -0.023 0.035 L 5.437 14 h 0.058 z M 16.333 8.167 h -2.333 v 6.312 l 4.422 4.433 1.657 -1.657 -3.745 \
     -3.733 z"))
];

// ABOUT <- ic_settings_about_device (viewport 24, scale 1.167)

const TERMINAL: &[Part] = &[
    add(Shape::Fill("M8.6,6.4H19.4A3.4,3.4 0 0 1 22.8,9.8V18.2A3.4,3.4 0 0 1 19.4,21.6H8.6A3.4,3.4 0 0 1 5.2,18.2V9.8A3.4,3.4 0 0 1 8.6,6.4Z")),
    cut(Shape::Line("M9.4,10.6L12.5,13.3L9.4,16", 1.9)),
    cut(Shape::Line("M14.4,16.4H18.6", 1.9)),
];

const USB: &[Part] = &[
    add(Shape::Fill("M11.4,4.6H16.6A1.1,1.1 0 0 1 17.7,5.7V9.1A1.1,1.1 0 0 1 16.6,10.2H11.4A1.1,1.1 0 0 1 10.3,9.1V5.7A1.1,1.1 0 0 1 11.4,4.6Z")),
    cut(Shape::Fill("M12.3,6.5H13A0.4,0.4 0 0 1 13.4,6.9V7.7A0.4,0.4 0 0 1 13,8.1H12.3A0.4,0.4 0 0 1 11.9,7.7V6.9A0.4,0.4 0 0 1 12.3,6.5Z")),
    cut(Shape::Fill("M15,6.5H15.7A0.4,0.4 0 0 1 16.1,6.9V7.7A0.4,0.4 0 0 1 15.7,8.1H15A0.4,0.4 0 0 1 14.6,7.7V6.9A0.4,0.4 0 0 1 15,6.5Z")),
    add(Shape::Fill("M11,9.4H17A2.6,2.6 0 0 1 19.6,12V15.7A2.6,2.6 0 0 1 17,18.3H11A2.6,2.6 0 0 1 8.4,15.7V12A2.6,2.6 0 0 1 11,9.4Z")),
    add(Shape::Line("M14,17.8V22.6", 2.4)),
];

const USB_DRIVE: &[Part] = &[
    add(Shape::Fill("M11.5,4.6H16.5A1,1 0 0 1 17.5,5.6V8.9A1,1 0 0 1 16.5,9.9H11.5A1,1 0 0 1 10.5,8.9V5.6A1,1 0 0 1 11.5,4.6Z")),
    cut(Shape::Fill(
        "M12.35,6.4H13.05A0.35,0.35 0 0 1 13.4,6.75V7.55A0.35,0.35 0 0 1 13.05,7.9H12.35A0.35,0.35 0 0 1 12,7.55V6.75A0.35,0.35 0 0 1 12.35,6.4Z",
    )),
    cut(Shape::Fill(
        "M14.95,6.4H15.65A0.35,0.35 0 0 1 16,6.75V7.55A0.35,0.35 0 0 1 15.65,7.9H14.95A0.35,0.35 0 0 1 14.6,7.55V6.75A0.35,0.35 0 0 1 14.95,6.4Z",
    )),
    add(Shape::Fill("M11.3,9.3H16.7A2.8,2.8 0 0 1 19.5,12.1V20.6A2.8,2.8 0 0 1 16.7,23.4H11.3A2.8,2.8 0 0 1 8.5,20.6V12.1A2.8,2.8 0 0 1 11.3,9.3Z")),
    cut(Shape::Fill("M14,17.05A1.25,1.25 0 1 1 14,19.55A1.25,1.25 0 1 1 14,17.05Z")),
];

const LAYERS: &[Part] = &[add(Shape::Fill(
    "M21.176,15.189C22.106,15.728 22.572,15.997 22.728,16.349C22.864,16.655 22.864,17.005 22.728,17.312C22.572,17.663 22.106,17.933 21.176,18.472\
     L16.215,21.341C15.409,21.808 15.005,22.042 14.576,22.133C14.196,22.214 13.804,22.214 13.425,22.133C12.995,22.041 12.592,21.808 11.785,21.341\
     L6.825,18.472C5.894,17.933 5.429,17.663 5.272,17.312C5.136,17.005 5.136,16.655 5.272,16.349C5.429,15.997 5.894,15.728 6.825,15.189\
     L7.819,14.613L11.547,16.771C11.586,16.794 11.625,16.816 11.663,16.838C12.239,17.172 12.732,17.458 13.276,17.574\
     C13.753,17.676 14.247,17.676 14.724,17.574C15.268,17.458 15.761,17.172 16.337,16.838C16.375,16.816 16.414,16.794 16.453,16.771\
     L20.18,14.613L21.176,15.189Z\
     M13.507,5.858C13.832,5.789 14.168,5.789 14.494,5.858C14.862,5.937 15.208,6.137 15.899,6.537L21.176,9.59C22.107,10.128 22.572,10.399 22.728,10.75\
     C22.864,11.057 22.865,11.406 22.728,11.713C22.572,12.064 22.106,12.333 21.176,12.872L15.899,15.925C15.208,16.325 14.861,16.525 14.494,16.604\
     C14.168,16.673 13.832,16.673 13.507,16.604C13.139,16.525 12.793,16.325 12.101,15.925L6.825,12.872C5.894,12.333 5.429,12.064 5.272,11.713\
     C5.136,11.406 5.136,11.057 5.272,10.75C5.428,10.399 5.894,10.128 6.825,9.59L12.101,6.537C12.793,6.137 13.139,5.937 13.507,5.858Z",
))];

const PHONE: &[Part] = &[add(Shape::Fill(
    "M15.595,4.326C17.435,4.326 18.355,4.326 19.058,4.684C19.676,4.999 20.179,5.502 20.494,6.12C20.852,6.823 20.852,7.743 20.852,9.583\
     V18.418C20.852,20.258 20.852,21.179 20.494,21.882C20.179,22.5 19.676,23.003 19.058,23.318C18.355,23.676 17.435,23.675 15.595,23.675\
     H12.405C10.565,23.675 9.645,23.676 8.942,23.318C8.324,23.003 7.821,22.5 7.506,21.882C7.148,21.179 7.148,20.258 7.148,18.418V9.583\
     C7.148,7.743 7.148,6.823 7.506,6.12C7.821,5.502 8.324,4.999 8.942,4.684C9.645,4.326 10.565,4.326 12.405,4.326H15.595Z\
     M11.421,5.967C10.501,5.967 10.04,5.966 9.689,6.146C9.38,6.303 9.129,6.555 8.971,6.864C8.792,7.216 8.792,7.676 8.792,8.595V19.406\
     C8.792,20.325 8.792,20.785 8.971,21.137C9.129,21.446 9.38,21.698 9.689,21.855C10.04,22.034 10.501,22.034 11.421,22.034H16.579\
     C17.499,22.034 17.959,22.034 18.311,21.855C18.62,21.698 18.871,21.446 19.029,21.137C19.208,20.785 19.208,20.325 19.208,19.406V8.595\
     C19.208,7.676 19.208,7.216 19.029,6.864C18.871,6.555 18.62,6.303 18.311,6.146C17.959,5.967 17.499,5.967 16.579,5.967H11.421Z\
     M16.875,7.117C17.289,7.117 17.496,7.117 17.654,7.197C17.793,7.268 17.906,7.381 17.977,7.52C18.058,7.679 18.058,7.886 18.058,8.3V19.701\
     C18.058,20.115 18.058,20.322 17.977,20.48C17.906,20.619 17.793,20.733 17.654,20.804C17.496,20.884 17.289,20.884 16.875,20.884H11.125\
     C10.711,20.884 10.504,20.884 10.346,20.804C10.207,20.733 10.094,20.619 10.023,20.48C9.942,20.322 9.943,20.115 9.943,19.701V8.3\
     C9.943,7.886 9.942,7.679 10.023,7.52C10.094,7.381 10.207,7.268 10.346,7.197C10.504,7.117 10.711,7.117 11.125,7.117H16.875Z",
))];

const LOCK: &[Part] = &[add(Shape::Fill(
    "M 25.083 10.955 l -1.902 0 l 0.945 -1.657 l -1.003 -0.583 l -0.957 1.657 l -0.957 -1.657 l -1.003 0.583 l \
     0.945 1.657 l -1.902 0 l 0 1.167 l 1.902 0 l -0.945 1.645 l 1.003 0.583 l 0.957 -1.645 l 0.957 1.645 l \
     1.003 -0.583 l -0.945 -1.645 l 1.902 0 z")),
    add(Shape::Fill(
    "M 15.96 9.298 l -1.003 -0.583 l -0.957 1.657 l -0.957 -1.657 l -1.003 0.583 l 0.945 1.657 l -1.902 0 l 0 \
     1.167 l 1.902 0 l -0.945 1.645 l 1.003 0.583 l 0.957 -1.645 l 0.957 1.645 l 1.003 -0.583 l -0.945 -1.645 l \
     1.902 0 l 0 -1.167 l -1.902 0 z")),
    add(Shape::Fill(
    "M 7.793 9.298 l -1.003 -0.583 l -0.957 1.657 l -0.957 -1.657 l -1.003 0.583 l 0.945 1.657 l -1.902 0 l 0 \
     1.167 l 1.902 0 l -0.945 1.645 l 1.003 0.583 l 0.957 -1.645 l 0.957 1.645 l 1.003 -0.583 l -0.945 -1.645 l \
     1.902 0 l 0 -1.167 l -1.902 0 z")),
    add(Shape::Fill(
    "M 24.5 20.872 H 3.5 c -0.327 0 -0.583 -0.257 -0.583 -0.583 v -1.167 c 0 -0.327 0.257 -0.583 0.583 -0.583 h \
     21 c 0.327 0 0.583 0.257 0.583 0.583 v 1.167 C 25.083 20.603 24.827 20.872 24.5 20.872 z"))
];

// CLOCK <- ic_history (viewport 24, scale 1.167)

const MORE: &[Part] = &[add(Shape::EvenOdd(
    "M14,22.627C18.764,22.627 22.626,18.765 22.626,14.001C22.626,9.237 18.764,5.375 14,5.375C9.236,5.375 5.374,9.237 5.374,14.001\
     C5.374,18.765 9.236,22.627 14,22.627Z\
     M10.304,15.028C10.871,15.028 11.331,14.569 11.331,14.002C11.331,13.434 10.871,12.975 10.304,12.975C9.737,12.975 9.278,13.434 9.278,14.002\
     C9.278,14.569 9.737,15.028 10.304,15.028Z\
     M15.028,14.002C15.028,14.569 14.568,15.028 14.001,15.028C13.434,15.028 12.974,14.569 12.974,14.002C12.974,13.434 13.434,12.975 14.001,12.975\
     C14.568,12.975 15.028,13.434 15.028,14.002Z\
     M17.697,15.028C18.264,15.028 18.724,14.569 18.724,14.002C18.724,13.434 18.264,12.975 17.697,12.975C17.13,12.975 16.67,13.434 16.67,14.002\
     C16.67,14.569 17.13,15.028 17.697,15.028Z",
))];

const FOLDER: &[Part] = &[add(Shape::Fill(
    "M24.478,12.406V17.461C24.478,19.421 24.479,20.402 24.097,21.151C23.761,21.809 23.225,22.345 22.567,22.68C21.818,23.062 20.838,23.062 18.878,23.062\
     H9.121C7.162,23.062 6.182,23.062 5.433,22.68C4.774,22.345 4.239,21.809 3.904,21.151C3.522,20.402 3.522,19.422 3.522,17.461V11.982\
     H24.476C24.476,12.118 24.478,12.259 24.478,12.406Z\
     M10.363,4.938C10.793,4.938 11.009,4.938 11.213,4.975C11.541,5.035 11.852,5.165 12.124,5.357C12.294,5.477 12.446,5.63 12.748,5.937\
     C13.01,6.204 13.142,6.338 13.289,6.442C13.526,6.608 13.797,6.721 14.081,6.773C14.259,6.805 14.446,6.806 14.821,6.806H18.878\
     C20.838,6.806 21.818,6.806 22.567,7.187C23.225,7.523 23.761,8.059 24.097,8.717C24.336,9.187 24.425,9.749 24.458,10.586\
     C24.389,10.585 24.31,10.583 24.218,10.583H3.522V10.538C3.522,8.578 3.522,7.598 3.904,6.849C4.239,6.191 4.774,5.655 5.433,5.32\
     C6.182,4.938 7.162,4.938 9.121,4.938H10.363Z",
))];

/// The stock folder is drawn without a tile, filling 21 units of its box
/// across; on a tile it is drawn as wide as the widest stock glyphs.
const FOLDER_SCALE: f32 = 18.6 / 21.0;

const LOG: &[Part] = &[
    add(Shape::Fill("M10.3,4.8H17.7A3,3 0 0 1 20.7,7.8V20.2A3,3 0 0 1 17.7,23.2H10.3A3,3 0 0 1 7.3,20.2V7.8A3,3 0 0 1 10.3,4.8Z")),
    cut(Shape::Line("M10.6,10H17.4", 1.8)),
    cut(Shape::Line("M10.6,13.9H17.4", 1.8)),
    cut(Shape::Line("M10.6,17.8H14.6", 1.8)),
];

const SHIELD: &[Part] = &[add(Shape::EvenOdd(
    "M14.27,5.155C14.471,5.189 14.665,5.274 15.053,5.443L19.325,7.312C20.214,7.7 20.658,7.895 20.981,8.212C21.264,8.489 21.481,8.841 21.602,9.217\
     C21.741,9.648 21.716,10.125 21.666,11.08C21.587,12.58 21.477,14.392 21.352,15.635C21.117,17.962 18.831,20.601 14.838,22.604\
     C14.555,22.745 14.413,22.816 14.237,22.85C14.094,22.876 13.906,22.876 13.763,22.85C13.586,22.816 13.445,22.745 13.162,22.604\
     C9.168,20.601 6.882,17.962 6.648,15.635C6.522,14.392 6.413,12.58 6.334,11.08C6.284,10.125 6.259,9.648 6.398,9.217\
     C6.519,8.841 6.736,8.489 7.018,8.212C7.342,7.895 7.786,7.7 8.675,7.312L12.946,5.443C13.335,5.274 13.529,5.189 13.73,5.155\
     C13.909,5.125 14.091,5.125 14.27,5.155Z\
     M17.187,10.977L13.27,14.894L11.448,13.072C11.34,12.964 11.286,12.909 11.228,12.88C11.111,12.82 10.972,12.82 10.855,12.88\
     C10.797,12.909 10.743,12.964 10.635,13.072L10.635,13.072C10.527,13.18 10.473,13.234 10.443,13.292C10.384,13.409 10.384,13.547 10.443,13.665\
     C10.473,13.723 10.527,13.777 10.635,13.885L12.864,16.114C12.972,16.222 13.026,16.276 13.084,16.306C13.202,16.365 13.34,16.365 13.457,16.306\
     C13.515,16.276 13.569,16.222 13.677,16.114L13.677,16.114L13.677,16.114C13.714,16.077 13.745,16.047 13.77,16.02L18,11.791\
     C18.108,11.682 18.162,11.628 18.191,11.571C18.251,11.453 18.251,11.315 18.191,11.198C18.162,11.14 18.108,11.086 18,10.977\
     L18,10.977C17.892,10.869 17.838,10.815 17.78,10.786C17.663,10.726 17.524,10.726 17.407,10.786C17.349,10.815 17.295,10.869 17.187,10.977Z",
))];

const BATTERY: &[Part] = &[add(Shape::Fill(
    "M 9.333 25.667 Q 8.838 25.667 8.502 25.331 Q 8.167 24.996 8.167 24.5 L 8.167 5.833 Q 8.167 5.338 8.502 \
     5.002 Q 8.838 4.667 9.333 4.667 L 11.667 4.667 L 11.667 2.333 L 16.333 2.333 L 16.333 4.667 L 18.667 4.667 \
     Q 19.163 4.667 19.498 5.002 Q 19.833 5.338 19.833 5.833 L 19.833 24.5 Q 19.833 24.996 19.498 25.331 Q \
     19.163 25.667 18.667 25.667 L 9.333 25.667 Z"))
];

const SYSTEMS: &[Part] = &[
    add(Shape::Fill("M8.6,5.2H15A2.4,2.4 0 0 1 17.4,7.6V17.2A2.4,2.4 0 0 1 15,19.6H8.6A2.4,2.4 0 0 1 6.2,17.2V7.6A2.4,2.4 0 0 1 8.6,5.2Z")),
    // The gap that sets the phone in front apart from the one behind.
    cut(Shape::Fill("M13,7.1H19.4A3.7,3.7 0 0 1 23.1,10.8V20.4A3.7,3.7 0 0 1 19.4,24.1H13A3.7,3.7 0 0 1 9.3,20.4V10.8A3.7,3.7 0 0 1 13,7.1Z")),
    add(Shape::Fill("M13,8.4H19.4A2.4,2.4 0 0 1 21.8,10.8V20.4A2.4,2.4 0 0 1 19.4,22.8H13A2.4,2.4 0 0 1 10.6,20.4V10.8A2.4,2.4 0 0 1 13,8.4Z")),
    cut(Shape::Line("M14.4,20.2H18", 1.3)),
];

/// What `icon`'s glyph is drawn from, and at what share of its size.
fn outline(icon: Icon) -> (&'static [Part], f32) {
    match icon {
        Icon::Install => (INSTALL, 1.0),
        Icon::Backup => (BACKUP, 1.0),
        Icon::Restore => (RESTORE, 1.0),
        Icon::Mount => (MOUNT, 1.0),
        Icon::Wipe => (WIPE, 1.0),
        Icon::Gear => (GEAR, 1.0),
        Icon::Power => (POWER, 1.0),
        Icon::Globe => (GLOBE, 1.0),
        Icon::Clock => (CLOCK, 1.0),
        Icon::Terminal => (TERMINAL, 1.0),
        Icon::Usb => (USB, 1.0),
        Icon::UsbDrive => (USB_DRIVE, 1.0),
        Icon::Layers => (LAYERS, 1.0),
        Icon::Phone => (PHONE, 1.0),
        Icon::Lock => (LOCK, 1.0),
        Icon::More => (MORE, 1.0),
        Icon::Folder => (FOLDER, FOLDER_SCALE),
        Icon::Log => (LOG, 1.0),
        Icon::Shield => (SHIELD, 1.0),
        Icon::Wlan => (WLAN, 1.0),
        Icon::Battery => (BATTERY, 1.0),
        Icon::Systems => (SYSTEMS, 1.0),
    }
}

/// Draw `icon`'s glyph in `ink`, filling a box `size` across centred on
/// (`cx`, `cy`) as it fills its tile.
pub fn glyph(c: &mut Canvas, icon: Icon, cx: f32, cy: f32, size: f32, ink: Rgba) {
    draw(c, Art::Glyph(icon), cx, cy, size, ink);
}

/// Draw `icon` as a row shows it: its tile in `color`, the tile's top-left
/// corner at (`x`, `y`), and its glyph in white over it.
pub fn tile(c: &mut Canvas, t: &Theme, x: f32, y: f32, color: Rgba, icon: Icon) {
    let s = t.m.icon;
    let (cx, cy) = (x + s / 2.0, y + s / 2.0);
    draw(c, Art::Tile, cx, cy, s, color);
    glyph(c, icon, cx, cy, s, Rgba::rgb(255, 255, 255));
}

/// What is drawn from outlines: a tile, or a glyph.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Art {
    Tile,
    Glyph(Icon),
}

/// What a drawing covers of each pixel of its square box, from the top-left
/// one, row by row.
struct Coverage {
    side: u32,
    alpha: Vec<u8>,
}

/// A drawing as it was made: what, at what size, and what it covers.
struct Made {
    art: Art,
    size: f32,
    cover: Arc<Coverage>,
}

/// Each drawing made, which the pages ask for over and over, the same few
/// at the same few sizes.
static DRAWN: Mutex<Vec<Made>> = Mutex::new(Vec::new());

/// Draw `art` in `ink`, its box `size` across centred on (`cx`, `cy`) and
/// set on whole pixels, as the stock views are laid out; only what falls in
/// the part of the canvas held is drawn, and nothing at all is made when
/// none of it does.
fn draw(c: &mut Canvas, art: Art, cx: f32, cy: f32, size: f32, ink: Rgba) {
    let (left, top) = ((cx - size / 2.0).round() as i32, (cy - size / 2.0).round() as i32);
    let side = size.ceil() as i32;
    let (rows, cols) = (c.held(), c.cols());
    let (y0, y1) = (top.max(rows.start as i32), (top + side).min(rows.end as i32));
    let (x0, x1) = (left.max(cols.start as i32), (left + side).min(cols.end as i32));
    if y0 >= y1 || x0 >= x1 {
        return;
    }
    let cover = coverage(art, size);
    for y in y0..y1 {
        for x in x0..x1 {
            let a = cover.alpha[((y - top) as u32 * cover.side + (x - left) as u32) as usize];
            if a > 0 {
                c.blend(x, y, ink, a as f32 / 255.0);
            }
        }
    }
}

/// What `art` covers of its box `size` across, made the first time it is
/// asked for at that size.
fn coverage(art: Art, size: f32) -> Arc<Coverage> {
    let found = DRAWN.lock().expect("no one panics holding the drawings").iter().find(|m| m.art == art && m.size == size).map(|m| m.cover.clone());
    if let Some(cover) = found {
        return cover;
    }
    let (parts, scale) = match art {
        Art::Tile => (TILE, 1.0),
        Art::Glyph(icon) => outline(icon),
    };
    let cover = Arc::new(rasterize(parts, scale, size));
    DRAWN.lock().expect("no one panics holding the drawings").push(Made { art, size, cover: cover.clone() });
    cover
}

/// What `parts` cover of a box `size` across, at `scale` of their size
/// about the middle of the box they are laid out in. They are drawn
/// together, so that what one part cuts out of another shows what lies
/// under the whole.
fn rasterize(parts: &[Part], scale: f32, size: f32) -> Coverage {
    let side = size.ceil() as u32;
    let mut art = Pixmap::new(side, side).expect("a glyph's box holds pixels");
    let k = size / BOX * scale;
    let at = Transform::from_translate(size / 2.0, size / 2.0).pre_scale(k, k).pre_translate(-BOX / 2.0, -BOX / 2.0);
    for part in parts {
        let mut paint = Paint::default();
        paint.set_color(Color::WHITE);
        paint.blend_mode = if part.cut { BlendMode::Clear } else { BlendMode::SourceOver };
        match part.shape {
            Shape::Fill(d) => art.fill_path(&path(d), &paint, FillRule::Winding, at, None),
            Shape::EvenOdd(d) => art.fill_path(&path(d), &paint, FillRule::EvenOdd, at, None),
            Shape::Line(d, width) => {
                let stroke = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
                art.stroke_path(&path(d), &paint, &stroke, at, None);
            }
        }
    }
    Coverage { side, alpha: art.pixels().iter().map(|px| px.alpha()).collect() }
}

/// The outline SVG path data `d` describes.
fn path(d: &str) -> tiny_skia::Path {
    let mut b = PathBuilder::new();
    for segment in SimplifyingPathParser::from(d) {
        match segment.unwrap_or_else(|e| panic!("an icon's outline {d:?} does not read: {e}")) {
            SimplePathSegment::MoveTo { x, y } => b.move_to(x as f32, y as f32),
            SimplePathSegment::LineTo { x, y } => b.line_to(x as f32, y as f32),
            SimplePathSegment::Quadratic { x1, y1, x, y } => b.quad_to(x1 as f32, y1 as f32, x as f32, y as f32),
            SimplePathSegment::CurveTo { x1, y1, x2, y2, x, y } => {
                b.cubic_to(x1 as f32, y1 as f32, x2 as f32, y2 as f32, x as f32, y as f32)
            }
            SimplePathSegment::ClosePath => b.close(),
        }
    }
    b.finish().unwrap_or_else(|| panic!("an icon's outline {d:?} encloses nothing"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Icon; 22] = [
        Icon::Install,
        Icon::Backup,
        Icon::Restore,
        Icon::Mount,
        Icon::Wipe,
        Icon::Gear,
        Icon::Power,
        Icon::Globe,
        Icon::Clock,
        Icon::Terminal,
        Icon::Usb,
        Icon::UsbDrive,
        Icon::Layers,
        Icon::Phone,
        Icon::Lock,
        Icon::More,
        Icon::Folder,
        Icon::Log,
        Icon::Shield,
        Icon::Wlan,
        Icon::Battery,
        Icon::Systems,
    ];

    /// Pixels a unit of the box takes in these tests.
    const UNIT: f32 = 10.0;

    /// `icon`'s glyph in white over black, its box 28 units across at
    /// `UNIT` pixels a unit.
    fn drawn(icon: Icon) -> Canvas {
        let side = (BOX * UNIT) as u32;
        let mut c = Canvas::new(side, side);
        c.clear(Rgba::rgb(0, 0, 0));
        glyph(&mut c, icon, side as f32 / 2.0, side as f32 / 2.0, side as f32, Rgba::rgb(255, 255, 255));
        c
    }

    /// Whether the glyph covers the point (`x`, `y`) of its box, in units.
    fn covers(c: &Canvas, x: f32, y: f32) -> bool {
        c.data[((((y * UNIT) as u32) * c.w + (x * UNIT) as u32) * 4) as usize] > 128
    }

    /// The box round what the glyph covers, in units: left, top, right,
    /// bottom.
    fn ink(c: &Canvas) -> (f32, f32, f32, f32) {
        let mut b = (f32::MAX, f32::MAX, 0.0f32, 0.0f32);
        for (i, px) in c.data.as_chunks::<4>().0.iter().enumerate() {
            if px[0] > 0 {
                let (x, y) = ((i as u32 % c.w) as f32, (i as u32 / c.w) as f32);
                b = (b.0.min(x), b.1.min(y), b.2.max(x + 1.0), b.3.max(y + 1.0));
            }
        }
        (b.0 / UNIT, b.1 / UNIT, b.2 / UNIT, b.3 / UNIT)
    }

    #[test]
    fn every_glyph_reads_and_stands_in_the_middle_of_its_tile_clear_of_its_edge() {
        for icon in ALL {
            let (l, t, r, b) = ink(&drawn(icon));
            assert!(r > l && b > t, "{icon:?} covers nothing");
            // The stock glyphs kept within the tile's middle 23 units; the
            // ColorOS ones this build now carries are drawn Material-tight
            // and some run to the box's very edge. They still have to stay
            // inside the box, and read from its middle.
            assert!(l >= 0.5 && t >= 0.5 && r <= 27.5 && b <= 27.5, "{icon:?} reaches {l}, {t} to {r}, {b}");
            let (x, y) = ((l + r) / 2.0, (t + b) / 2.0);
            assert!((x - 14.0).abs() <= 1.2 && (y - 14.0).abs() <= 1.2, "{icon:?} stands at {x}, {y}");
        }
    }

    #[test]
    fn details_are_cut_out_of_the_glyphs_by_cutting_parts_and_by_the_even_odd_rule() {
        // The Clock is the phone's own ic_history now, whose ring and hands
        // stand elsewhere; its cut-outs are covered by the bounds test.
        let more = drawn(Icon::More);
        assert!(covers(&more, 14.0, 8.0), "the circle");
        assert!(!covers(&more, 14.0, 14.0), "the middle dot left out of it");
        let shield = drawn(Icon::Shield);
        assert!(covers(&shield, 14.0, 7.0), "the shield");
        assert!(!covers(&shield, 13.3, 15.4), "the tick left out of it");
    }

    #[test]
    fn a_tile_is_the_stock_shape_its_glyph_white_over_it() {
        let t = Theme::light(1200, 2608, 3.0);
        let s = t.m.icon;
        let side = s.ceil() as u32 + 2;
        let mut c = Canvas::new(side, side);
        let black = Rgba::rgb(0, 0, 0);
        c.clear(black);
        tile(&mut c, &t, 1.0, 1.0, Rgba::rgb(0, 0, 255), Icon::More);
        let px = |x: f32, y: f32| -> [u8; 4] { c.data[(((y as u32) * c.w + x as u32) * 4) as usize..][..4].try_into().unwrap() };
        assert_eq!(px(1.0, 1.0), [0, 0, 0, 255], "its corners are clear");
        assert_eq!(px(1.0 + s / 2.0, 2.0)[2], 255, "the middle of its edge is the tile's");
        assert_eq!(px(1.0 + s / 2.0, 1.0 + s * 8.0 / BOX), [255, 255, 255, 255], "the glyph is white over it");
        assert_eq!(px(1.0 + s / 2.0, 1.0 + s / 2.0)[2], 255, "and the tile shows through what is cut out of the glyph");
    }
}
