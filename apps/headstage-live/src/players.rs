//! How to send a film to the film output, player by player. What is said here was measured, and
//! docs/films.md has the numbers.

use headstage_ui::PlayerHelp;
use std::sync::Arc;

const HELP: [(&str, &str); 3] = [
    (
        "VLC",
        "In the menu Audio, open Audio Device and choose \"Open Headstage films (7.1)\". Nothing \
         else is needed. If the menu has no such line, start the film first.",
    ),
    (
        "mpv",
        "Start it with --audio-device=pipewire/open_headstage_films_sink, or put \
         audio-device=pipewire/open_headstage_films_sink into mpv.conf. Nothing else is needed, \
         as long as mpv.conf does not set audio-channels=stereo.",
    ),
    (
        "Jellyfin Media Player",
        "It uses mpv inside. Choose \"Open Headstage films (7.1)\" as its audio device and let it \
         send all channels instead of stereo. This one was not tried out here.",
    ),
];

pub fn help() -> Arc<[PlayerHelp]> {
    HELP.iter()
        .map(|(player, text)| PlayerHelp {
            player: (*player).into(),
            text: (*text).into(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::FILM_SINK;

    const FILMS: &str = include_str!("../../../docs/films.md");
    const ROOMS: &str = include_str!("../../../docs/rooms.md");
    const MAKE: &str = "python3 tools/make_rooms.py --film";

    /// The guide sends the reader to the page about rooms, which has to send them back.
    #[test]
    fn the_guide_leads_to_the_film_rooms_and_back() {
        assert!(FILMS.contains(MAKE) && FILMS.contains("(rooms.md)"));
        let (_, rest) = ROOMS.split_once("### Film rooms").expect("a section");
        let section = rest.split("\n#").next().unwrap_or(rest);
        assert!(section.contains(MAKE));
        assert!(section.contains("(films.md)"), "{section}");
        assert!(!section.contains("cannot play"), "{section}");
    }

    #[test]
    fn the_guide_and_the_window_name_the_real_output() {
        let mpv = format!("audio-device=pipewire/{FILM_SINK}");
        assert!(FILMS.contains(&mpv) && help()[1].text.contains(&mpv));
        for text in [FILMS, &help()[0].text, &help()[2].text] {
            assert!(text.contains("Open Headstage films (7.1)"), "{text}");
        }
    }
}
