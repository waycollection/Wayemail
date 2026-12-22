//! Icons, outlined as Wayplorer's: 1.8 px strokes with round ends, on a 24 px grid.

macro_rules! outline {
    ($name:ident, $body:literal) => {
        pub const $name: &[u8] = concat!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"##,
            $body,
            "</svg>"
        )
        .as_bytes();
    };
}

outline!(
    INBOX,
    r#"<path d="M4 13.5 6.3 6.6A2 2 0 0 1 8.2 5.2h7.6a2 2 0 0 1 1.9 1.4L20 13.5V17a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z"/><path d="M4 13.5h4.2l1.3 2.3h5l1.3-2.3H20"/>"#
);
outline!(
    STAR,
    r#"<path d="m12 4 2.5 5.1 5.6.8-4 4 .9 5.6-5-2.7-5 2.7.9-5.6-4-4 5.6-.8z"/>"#
);
outline!(IMPORTANT, r#"<path d="M4.5 6.5h10l5 5.5-5 5.5h-10L8.5 12z"/>"#);
outline!(
    SEND,
    r#"<path d="M20 4 10.5 13.5M20 4l-6 16-3.5-6.5L4 10z"/>"#
);
outline!(
    DRAFT,
    r#"<path d="M14 3.5H7.5a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2V8z"/><path d="M14 3.5V8h4.5M9 12.5h6M9 16h4"/>"#
);
outline!(
    TRASH,
    r#"<path d="M4.5 6.5h15M9.5 6.5V5A1.5 1.5 0 0 1 11 3.5h2A1.5 1.5 0 0 1 14.500 5v1.5M6.5 6.5l.8 12.100a2 2 0 0 0 2 1.900h5.400a2 2 0 0 0 2-1.900l.8-12.100M10 10.500v6M14 10.500v6"/>"#
);
outline!(
    LABEL,
    r#"<path d="M4 6.500a2 2 0 0 1 2-2h7.500L20.500 12l-7 7.500H6a2 2 0 0 1-2-2z"/>"#
);
outline!(
    ARCHIVE,
    r#"<rect x="3.500" y="4.500" width="17" height="4.500" rx="1.500"/><path d="M5 9v8.500a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V9M10 13h4"/>"#
);
outline!(
    MAIL,
    r#"<rect x="3.500" y="5.500" width="17" height="13" rx="2.500"/><path d="m4.500 7.500 7.500 6 7.500-6"/>"#
);
outline!(
    MAIL_OPEN,
    r#"<path d="M3.500 10.500 12 4l8.500 6.500V17a2.500 2.500 0 0 1-2.500 2.500H6A2.500 2.500 0 0 1 3.500 17z"/><path d="m4.500 11.500 7.500 4.500 7.500-4.500"/>"#
);
outline!(
    CLIP,
    r#"<path d="m19 11.500-7 7a4.400 4.400 0 0 1-6.300-6.300l7.300-7.200a3 3 0 0 1 4.200 4.200l-7.200 7.200a1.500 1.500 0 0 1-2.100-2.100l6.500-6.500"/>"#
);
outline!(
    REFRESH,
    r#"<path d="M19.500 12a7.500 7.500 0 1 1-2.300-5.400M19.500 4v4h-4"/>"#
);
outline!(
    SETTINGS,
    r#"<path d="M4 7.500h9M17 7.500h3M4 16.500h3M11 16.500h9"/><circle cx="15" cy="7.500" r="2"/><circle cx="9" cy="16.500" r="2"/>"#
);
outline!(
    OFFLINE,
    r#"<path d="M4 4l16 16M8 8.300A5.500 5.500 0 0 0 7 19h10M19.700 17.500A4 4 0 0 0 17.500 11 5.500 5.500 0 0 0 12 6.500"/>"#
);
outline!(
    SPAM,
    r#"<path d="M8.500 3.500h7l5 5v7l-5 5h-7l-5-5v-7z"/><path d="M12 8v4.500M12 15.800v.1"/>"#
);
outline!(CLOCK, r#"<circle cx="12" cy="12" r="8.500"/><path d="M12 7.500V12l3 2"/>"#);
outline!(CHECK, r#"<path d="m5 12.500 4.500 4.500L19 7.500"/>"#);
outline!(
    MORE,
    r#"<path d="M6 12h.01M12 12h.01M18 12h.01" stroke-width="2.600"/>"#
);
outline!(CHEVRON_DOWN, r#"<path d="m6 9.500 6 6 6-6"/>"#);
outline!(CLOSE, r#"<path d="M6 6l12 12M18 6 6 18" stroke-width="2.600"/>"#);
outline!(BOLD, r#"<path d="M7.500 5h5a3.500 3.500 0 0 1 0 7h-5zM7.500 12h6a3.500 3.500 0 0 1 0 7h-6z"/>"#);
outline!(ITALIC, r#"<path d="M10.500 5h6M7.500 19h6M14 5l-4 14"/>"#);
outline!(UNDERLINE, r#"<path d="M7.500 4.500V11a4.500 4.500 0 0 0 9 0V4.500M6.500 19.500h11"/>"#);
outline!(
    LINK,
    r#"<path d="M10 14a4 4 0 0 0 5.700 0l2.800-2.800a4 4 0 0 0-5.700-5.700L11.500 6.800M14 10a4 4 0 0 0-5.700 0l-2.800 2.800a4 4 0 0 0 5.700 5.700l1.300-1.300"/>"#
);
outline!(BULLETS, r#"<path d="M9.500 6.500h10M9.500 12h10M9.500 17.500h10"/><path d="M5 6.500h.01M5 12h.01M5 17.500h.01" stroke-width="2.600"/>"#);
outline!(QUOTE, r#"<path d="M5 5.500v13M9.500 8h10M9.500 12h10M9.500 16h6"/>"#);
outline!(
    COMPOSE,
    r#"<path d="M12.500 5H7a2.500 2.500 0 0 0-2.500 2.500V17A2.500 2.500 0 0 0 7 19.500h9.500A2.500 2.500 0 0 0 19 17v-5.500"/><path d="m10 14 .6-2.900L18 3.700l2.300 2.300-7.400 7.400z"/>"#
);
outline!(REPLY, r#"<path d="M9.500 6 4 11.500 9.500 17M4 11.500h9a6.500 6.500 0 0 1 6.500 6.500"/>"#);
outline!(REPLY_ALL, r#"<path d="M7.500 6 2 11.500 7.500 17M12 6l-5.500 5.500L12 17M6.500 11.500H14a6.500 6.500 0 0 1 6.500 6.500"/>"#);
outline!(FORWARD, r#"<path d="M14.500 6 20 11.500 14.500 17M20 11.500h-9A6.500 6.500 0 0 0 4.500 18"/>"#);
outline!(SEARCH, r#"<circle cx="11" cy="11" r="6.500"/><path d="m16 16 4 4"/>"#);
outline!(PLUS, r#"<path d="M12 5.500v13M5.500 12h13"/>"#);
outline!(LEAVE, r#"<path d="M10 4.500H7a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2h3M15 8l4 4-4 4M19 12h-9"/>"#);
outline!(SAVE, r#"<path d="M12 4.500v10M8 11l4 4 4-4M5 19.500h14"/>"#);

outline!(
    OUTBOX,
    r#"<path d="M4 13.5V17a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-3.5"/><path d="M12 15V4.5"/><path d="m8 8.5 4-4 4 4"/>"#
);
