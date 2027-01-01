# Software Bill of Materials (SBOM)

This lists every third-party crate in `Cargo.lock`, with the licence that the crate itself states.
Many of them are only used on other systems, for building or for tests, and are not part of the
plugin.

Not listed: libraries of the system that the plugin is linked with, such as `libmysofa`, and the
crates of `xtask`, a build tool that is not part of the workspace.

Written by `tools/sbom.py`. Do not edit it by hand.

| Crate | Version | License(s) |
| :--- | :--- | :--- |
| ab_glyph | 0.2.29 | Apache-2.0 |
| ab_glyph_rasterizer | 0.1.8 | Apache-2.0 |
| addr2line | 0.22.0 | Apache-2.0 OR MIT |
| adler | 1.0.2 | 0BSD OR Apache-2.0 OR MIT |
| adler2 | 2.0.1 | 0BSD OR Apache-2.0 OR MIT |
| ahash | 0.8.12 | Apache-2.0 OR MIT |
| aho-corasick | 1.1.3 | MIT OR Unlicense |
| alsa | 0.7.1 | Apache-2.0 OR MIT |
| alsa | 0.9.1 | Apache-2.0 OR MIT |
| alsa-sys | 0.3.1 | MIT |
| android-activity | 0.6.0 | Apache-2.0 OR MIT |
| android-properties | 0.2.2 | MIT |
| android_system_properties | 0.1.7 | Apache-2.0 OR MIT |
| annotate-snippets | 0.11.5 | Apache-2.0 OR MIT |
| anstream | 0.6.19 | Apache-2.0 OR MIT |
| anstyle | 1.0.11 | Apache-2.0 OR MIT |
| anstyle-parse | 0.2.7 | Apache-2.0 OR MIT |
| anstyle-query | 1.1.3 | Apache-2.0 OR MIT |
| anstyle-wincon | 3.0.9 | Apache-2.0 OR MIT |
| anyhow | 1.0.98 | Apache-2.0 OR MIT |
| anymap3 | 1.0.1 | Apache-2.0 OR BlueOak-1.0.0 OR MIT |
| arboard | 3.7.0 | Apache-2.0 OR MIT |
| arrayvec | 0.7.9 | Apache-2.0 OR MIT |
| as-raw-xcb-connection | 1.0.1 | Apache-2.0 OR MIT |
| ash | 0.38.0+1.3.281 | Apache-2.0 OR MIT |
| assert_no_alloc | 1.1.2 (git a6fb4f6) | BSD-1-Clause |
| atomic-waker | 1.1.2 | Apache-2.0 OR MIT |
| atomic_float | 0.1.0 | Apache-2.0 OR MIT OR Zlib |
| atomic_refcell | 0.1.13 | Apache-2.0 OR MIT |
| atty | 0.2.14 | MIT |
| autocfg | 1.4.0 | Apache-2.0 OR MIT |
| backtrace | 0.3.73 | Apache-2.0 OR MIT |
| base64 | 0.22.1 | Apache-2.0 OR MIT |
| baseview | 0.1.0 (git 579130e) | Apache-2.0 OR MIT |
| baseview | 0.1.0 (git 9a0b42c) | Apache-2.0 OR MIT |
| bindgen | 0.72.1 | BSD-3-Clause |
| biquad | 0.4.2 | Apache-2.0 OR MIT |
| bit-set | 0.8.0 | Apache-2.0 OR MIT |
| bit-vec | 0.8.0 | Apache-2.0 OR MIT |
| bitflags | 1.3.2 | Apache-2.0 OR MIT |
| bitflags | 2.13.2 | Apache-2.0 OR MIT |
| block | 0.1.6 | MIT |
| block2 | 0.5.1 | MIT |
| bumpalo | 3.20.3 | Apache-2.0 OR MIT |
| bytemuck | 1.23.0 | Apache-2.0 OR MIT OR Zlib |
| bytemuck_derive | 1.9.3 | Apache-2.0 OR MIT OR Zlib |
| byteorder-lite | 0.1.0 | MIT OR Unlicense |
| bytes | 1.12.1 | MIT |
| cache-padded | 1.3.0 | Apache-2.0 OR MIT |
| calloop | 0.13.0 | MIT |
| calloop | 0.14.5 | MIT |
| calloop-wayland-source | 0.3.0 | MIT |
| calloop-wayland-source | 0.4.2 | MIT |
| cc | 1.2.26 | Apache-2.0 OR MIT |
| cesu8 | 1.1.0 | Apache-2.0 OR MIT |
| cexpr | 0.6.0 | Apache-2.0 OR MIT |
| cfg-expr | 0.20.11 | Apache-2.0 OR MIT |
| cfg-if | 1.0.0 | Apache-2.0 OR MIT |
| cfg_aliases | 0.2.1 | MIT |
| cgl | 0.3.2 | Apache-2.0 OR MIT |
| clang-sys | 1.8.1 | Apache-2.0 |
| clap | 4.5.41 | Apache-2.0 OR MIT |
| clap-sys | 0.5.0 (git 25d7f53) | Apache-2.0 OR MIT |
| clap_builder | 4.5.41 | Apache-2.0 OR MIT |
| clap_derive | 4.5.41 | Apache-2.0 OR MIT |
| clap_lex | 0.7.5 | Apache-2.0 OR MIT |
| clipboard-win | 5.4.0 | BSL-1.0 |
| cocoa | 0.24.1 | Apache-2.0 OR MIT |
| cocoa-foundation | 0.1.2 | Apache-2.0 OR MIT |
| codespan-reporting | 0.11.1 | Apache-2.0 |
| colorchoice | 1.0.4 | Apache-2.0 OR MIT |
| combine | 4.6.7 | MIT |
| concurrent-queue | 2.5.0 | Apache-2.0 OR MIT |
| cookie-factory | 0.3.3 | MIT |
| copypasta | 0.10.2 | Apache-2.0 OR MIT |
| core-foundation | 0.10.1 | Apache-2.0 OR MIT |
| core-foundation | 0.9.4 | Apache-2.0 OR MIT |
| core-foundation-sys | 0.8.7 | Apache-2.0 OR MIT |
| core-graphics | 0.22.3 | Apache-2.0 OR MIT |
| core-graphics | 0.23.2 | Apache-2.0 OR MIT |
| core-graphics-types | 0.1.3 | Apache-2.0 OR MIT |
| coreaudio-rs | 0.11.3 | Apache-2.0 OR MIT |
| coreaudio-sys | 0.2.17 | MIT |
| coremidi | 0.6.0 | MIT |
| coremidi-sys | 3.2.0 | MIT |
| cpal | 0.15.3 | Apache-2.0 |
| crc32fast | 1.5.6 | Apache-2.0 OR MIT |
| crossbeam | 0.8.4 | Apache-2.0 OR MIT |
| crossbeam-channel | 0.5.15 | Apache-2.0 OR MIT |
| crossbeam-deque | 0.8.6 | Apache-2.0 OR MIT |
| crossbeam-epoch | 0.9.18 | Apache-2.0 OR MIT |
| crossbeam-queue | 0.3.12 | Apache-2.0 OR MIT |
| crossbeam-utils | 0.8.21 | Apache-2.0 OR MIT |
| crunchy | 0.2.4 | MIT |
| csv | 1.3.1 | MIT OR Unlicense |
| csv-core | 0.1.12 | MIT OR Unlicense |
| cursor-icon | 1.2.0 | Apache-2.0 OR MIT OR Zlib |
| dasp_sample | 0.11.0 | Apache-2.0 OR MIT |
| deranged | 0.4.0 | Apache-2.0 OR MIT |
| directories | 6.0.0 | Apache-2.0 OR MIT |
| dirs | 5.0.1 | Apache-2.0 OR MIT |
| dirs-sys | 0.4.1 | Apache-2.0 OR MIT |
| dirs-sys | 0.5.0 | Apache-2.0 OR MIT |
| dispatch | 0.2.0 | MIT |
| dispatch2 | 0.3.1 | Apache-2.0 OR MIT OR Zlib |
| displaydoc | 0.2.7 | Apache-2.0 OR MIT |
| dlib | 0.5.2 | MIT |
| document-features | 0.2.12 | Apache-2.0 OR MIT |
| downcast-rs | 1.2.1 | Apache-2.0 OR MIT |
| dpi | 0.1.2 | Apache-2.0 AND MIT |
| dunce | 1.0.5 | Apache-2.0 OR CC0-1.0 OR MIT-0 |
| ecolor | 0.31.1 | Apache-2.0 OR MIT |
| eframe | 0.31.1 | Apache-2.0 OR MIT |
| egui | 0.31.1 | Apache-2.0 OR MIT |
| egui-baseview | 0.5.0 (git ec70c3f) | MIT |
| egui-file-dialog | 0.10.0 | MIT |
| egui-wgpu | 0.31.1 | Apache-2.0 OR MIT |
| egui-winit | 0.31.1 | Apache-2.0 OR MIT |
| egui_glow | 0.31.1 | Apache-2.0 OR MIT |
| either | 1.15.0 | Apache-2.0 OR MIT |
| emath | 0.31.1 | Apache-2.0 OR MIT |
| epaint | 0.31.1 | Apache-2.0 OR MIT |
| epaint_default_fonts | 0.31.1 | (MIT OR Apache-2.0) AND OFL-1.1 AND Ubuntu-font-1.0 |
| equivalent | 1.0.2 | Apache-2.0 OR MIT |
| errno | 0.3.12 | Apache-2.0 OR MIT |
| error-code | 3.3.2 | BSL-1.0 |
| fax | 0.2.7 | MIT |
| fdeflate | 0.3.7 | Apache-2.0 OR MIT |
| flate2 | 1.1.11 | Apache-2.0 OR MIT |
| foldhash | 0.1.5 | Zlib |
| foreign-types | 0.3.2 | Apache-2.0 OR MIT |
| foreign-types | 0.5.0 | Apache-2.0 OR MIT |
| foreign-types-macros | 0.2.3 | Apache-2.0 OR MIT |
| foreign-types-shared | 0.1.1 | Apache-2.0 OR MIT |
| foreign-types-shared | 0.3.1 | Apache-2.0 OR MIT |
| form_urlencoded | 1.2.2 | Apache-2.0 OR MIT |
| gethostname | 0.4.3 | Apache-2.0 |
| getrandom | 0.2.16 | Apache-2.0 OR MIT |
| getrandom | 0.3.4 | Apache-2.0 OR MIT |
| gimli | 0.29.0 | Apache-2.0 OR MIT |
| gl_generator | 0.14.0 | Apache-2.0 |
| glob | 0.3.2 | Apache-2.0 OR MIT |
| glow | 0.16.0 | Apache-2.0 OR MIT OR Zlib |
| glutin | 0.32.3 | Apache-2.0 |
| glutin-winit | 0.5.0 | MIT |
| glutin_egl_sys | 0.7.1 | Apache-2.0 |
| glutin_glx_sys | 0.6.1 | Apache-2.0 |
| glutin_wgl_sys | 0.6.1 | Apache-2.0 |
| gpu-alloc | 0.6.2 | Apache-2.0 OR MIT |
| gpu-alloc-types | 0.3.1 | Apache-2.0 OR MIT |
| gpu-descriptor | 0.3.2 | Apache-2.0 OR MIT |
| gpu-descriptor-types | 0.2.0 | Apache-2.0 OR MIT |
| half | 2.6.0 | Apache-2.0 OR MIT |
| hashbrown | 0.15.5 | Apache-2.0 OR MIT |
| hashbrown | 0.17.1 | Apache-2.0 OR MIT |
| heck | 0.5.0 | Apache-2.0 OR MIT |
| hermit-abi | 0.1.19 | Apache-2.0 OR MIT |
| hermit-abi | 0.5.1 | Apache-2.0 OR MIT |
| hexf-parse | 0.2.1 | CC0-1.0 |
| hound | 3.5.1 | Apache-2.0 |
| icu_collections | 2.1.1 | Unicode-3.0 |
| icu_locale_core | 2.1.1 | Unicode-3.0 |
| icu_normalizer | 2.1.1 | Unicode-3.0 |
| icu_normalizer_data | 2.1.1 | Unicode-3.0 |
| icu_properties | 2.1.2 | Unicode-3.0 |
| icu_properties_data | 2.1.2 | Unicode-3.0 |
| icu_provider | 2.1.1 | Unicode-3.0 |
| idna | 1.1.0 | Apache-2.0 OR MIT |
| idna_adapter | 1.2.1 | Apache-2.0 OR MIT |
| image | 0.25.9 | Apache-2.0 OR MIT |
| indexmap | 2.14.2 | Apache-2.0 OR MIT |
| is-docker | 0.2.0 | MIT |
| is-wsl | 0.4.0 | MIT |
| is_terminal_polyfill | 1.70.1 | Apache-2.0 OR MIT |
| itertools | 0.10.5 | Apache-2.0 OR MIT |
| itoa | 1.0.15 | Apache-2.0 OR MIT |
| jack | 0.11.4 | MIT |
| jack-sys | 0.5.1 | Apache-2.0 OR MIT |
| jni | 0.21.1 | Apache-2.0 OR MIT |
| jni-sys | 0.3.0 | Apache-2.0 OR MIT |
| jobserver | 0.1.33 | Apache-2.0 OR MIT |
| js-sys | 0.3.77 | Apache-2.0 OR MIT |
| keyboard-types | 0.6.2 | Apache-2.0 OR MIT |
| khronos-egl | 6.0.0 | Apache-2.0 OR MIT |
| khronos_api | 3.1.0 | Apache-2.0 |
| lazy_static | 1.5.0 | Apache-2.0 OR MIT |
| libc | 0.2.192 | Apache-2.0 OR MIT |
| libloading | 0.7.4 | ISC |
| libloading | 0.8.8 | ISC |
| libm | 0.1.4 | Apache-2.0 OR MIT |
| libredox | 0.1.25 | MIT |
| libspa | 0.10.1 | MIT |
| libspa-sys | 0.10.1 | MIT |
| linux-raw-sys | 0.12.1 | Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT |
| linux-raw-sys | 0.4.15 | Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT |
| litemap | 0.8.3 | Unicode-3.0 |
| litrs | 1.1.0 | Apache-2.0 OR MIT |
| lock_api | 0.4.13 | Apache-2.0 OR MIT |
| log | 0.4.27 | Apache-2.0 OR MIT |
| mach2 | 0.4.3 | Apache-2.0 OR BSD-2-Clause OR MIT |
| malloc_buf | 0.0.6 | MIT |
| memchr | 2.7.4 | MIT OR Unlicense |
| memmap2 | 0.9.12 | Apache-2.0 OR MIT |
| memoffset | 0.6.5 | MIT |
| memoffset | 0.9.1 | MIT |
| metal | 0.31.0 | Apache-2.0 OR MIT |
| midi-consts | 0.1.0 | Apache-2.0 OR MIT |
| midir | 0.9.1 | MIT |
| minimal-lexical | 0.2.1 | Apache-2.0 OR MIT |
| miniz_oxide | 0.7.4 | Apache-2.0 OR MIT OR Zlib |
| miniz_oxide | 0.8.9 | Apache-2.0 OR MIT OR Zlib |
| miniz_oxide | 0.9.1 | Apache-2.0 OR MIT OR Zlib |
| moxcms | 0.7.11 | Apache-2.0 OR BSD-3-Clause |
| naga | 24.0.0 | Apache-2.0 OR MIT |
| ndk | 0.8.0 | Apache-2.0 OR MIT |
| ndk | 0.9.0 | Apache-2.0 OR MIT |
| ndk-context | 0.1.1 | Apache-2.0 OR MIT |
| ndk-sys | 0.5.0+25.2.9519653 | Apache-2.0 OR MIT |
| ndk-sys | 0.6.0+11769913 | Apache-2.0 OR MIT |
| nih_log | 0.3.1 | ISC |
| nih_plug | 0.0.0 (git ecfd632) | ISC |
| nih_plug_derive | 0.1.0 (git ecfd632) | ISC |
| nih_plug_egui | 0.0.0 (git ecfd632) | ISC |
| nix | 0.22.3 | MIT |
| nix | 0.24.3 | MIT |
| nohash-hasher | 0.2.0 | Apache-2.0 OR MIT |
| nom | 7.1.3 | MIT |
| nom | 8.0.0 | MIT |
| num-complex | 0.4.6 | Apache-2.0 OR MIT |
| num-conv | 0.1.0 | Apache-2.0 OR MIT |
| num-derive | 0.4.2 | Apache-2.0 OR MIT |
| num-integer | 0.1.46 | Apache-2.0 OR MIT |
| num-traits | 0.2.19 | Apache-2.0 OR MIT |
| num_enum | 0.7.3 | Apache-2.0 OR BSD-3-Clause OR MIT |
| num_enum_derive | 0.7.3 | Apache-2.0 OR BSD-3-Clause OR MIT |
| num_threads | 0.1.7 | Apache-2.0 OR MIT |
| objc | 0.2.7 | MIT |
| objc-sys | 0.3.5 | MIT |
| objc2 | 0.5.2 | MIT |
| objc2 | 0.6.5 | MIT |
| objc2-app-kit | 0.2.2 | MIT |
| objc2-app-kit | 0.3.1 | Apache-2.0 OR MIT OR Zlib |
| objc2-cloud-kit | 0.2.2 | MIT |
| objc2-contacts | 0.2.2 | MIT |
| objc2-core-data | 0.2.2 | MIT |
| objc2-core-foundation | 0.3.1 | Apache-2.0 OR MIT OR Zlib |
| objc2-core-graphics | 0.3.1 | Apache-2.0 OR MIT OR Zlib |
| objc2-core-image | 0.2.2 | MIT |
| objc2-core-location | 0.2.2 | MIT |
| objc2-encode | 4.1.0 | MIT |
| objc2-foundation | 0.2.2 | MIT |
| objc2-foundation | 0.3.1 | MIT |
| objc2-io-kit | 0.3.1 | Apache-2.0 OR MIT OR Zlib |
| objc2-io-surface | 0.3.1 | Apache-2.0 OR MIT OR Zlib |
| objc2-link-presentation | 0.2.2 | MIT |
| objc2-metal | 0.2.2 | MIT |
| objc2-quartz-core | 0.2.2 | MIT |
| objc2-symbols | 0.2.2 | MIT |
| objc2-ui-kit | 0.2.2 | MIT |
| objc2-uniform-type-identifiers | 0.2.2 | MIT |
| objc2-user-notifications | 0.2.2 | MIT |
| object | 0.36.7 | Apache-2.0 OR MIT |
| oboe | 0.6.1 | Apache-2.0 |
| oboe-sys | 0.6.1 | Apache-2.0 |
| once_cell | 1.21.3 | Apache-2.0 OR MIT |
| once_cell_polyfill | 1.70.1 | Apache-2.0 OR MIT |
| open | 5.3.2 | MIT |
| option-ext | 0.2.0 | MPL-2.0 |
| orbclient | 0.3.48 | MIT |
| ordered-float | 4.6.0 | MIT |
| owned_ttf_parser | 0.25.0 | Apache-2.0 |
| parking_lot | 0.12.4 | Apache-2.0 OR MIT |
| parking_lot_core | 0.9.11 | Apache-2.0 OR MIT |
| paste | 1.0.15 | Apache-2.0 OR MIT |
| pathdiff | 0.2.3 | Apache-2.0 OR MIT |
| percent-encoding | 2.3.1 | Apache-2.0 OR MIT |
| pin-project | 1.1.10 | Apache-2.0 OR MIT |
| pin-project-internal | 1.1.10 | Apache-2.0 OR MIT |
| pin-project-lite | 0.2.16 | Apache-2.0 OR MIT |
| pipewire | 0.10.1 | MIT |
| pipewire-sys | 0.10.1 | MIT |
| pkg-config | 0.3.32 | Apache-2.0 OR MIT |
| plain | 0.2.3 | Apache-2.0 OR MIT |
| png | 0.18.1 | Apache-2.0 OR MIT |
| polling | 3.8.0 | Apache-2.0 OR MIT |
| potential_utf | 0.1.4 | Unicode-3.0 |
| powerfmt | 0.2.0 | Apache-2.0 OR MIT |
| ppv-lite86 | 0.2.21 | Apache-2.0 OR MIT |
| prettyplease | 0.2.33 | Apache-2.0 OR MIT |
| primal-check | 0.3.4 | Apache-2.0 OR MIT |
| proc-macro-crate | 3.3.0 | Apache-2.0 OR MIT |
| proc-macro2 | 1.0.95 | Apache-2.0 OR MIT |
| profiling | 1.0.16 | Apache-2.0 OR MIT |
| pxfm | 0.1.30 | Apache-2.0 OR BSD-3-Clause |
| quick-error | 2.0.1 | Apache-2.0 OR MIT |
| quick-xml | 0.41.0 | MIT |
| quote | 1.0.40 | Apache-2.0 OR MIT |
| r-efi | 5.3.0 | Apache-2.0 OR LGPL-2.1-or-later OR MIT |
| rand | 0.8.5 | Apache-2.0 OR MIT |
| rand_chacha | 0.3.1 | Apache-2.0 OR MIT |
| rand_core | 0.6.4 | Apache-2.0 OR MIT |
| raw-window-handle | 0.5.2 | Apache-2.0 OR MIT OR Zlib |
| raw-window-handle | 0.6.2 | Apache-2.0 OR MIT OR Zlib |
| realfft | 3.5.0 | MIT |
| redox_syscall | 0.4.1 | MIT |
| redox_syscall | 0.5.12 | MIT |
| redox_syscall | 0.9.5 | MIT |
| redox_users | 0.4.6 | MIT |
| redox_users | 0.5.0 | MIT |
| regex | 1.11.1 | Apache-2.0 OR MIT |
| regex-automata | 0.4.9 | Apache-2.0 OR MIT |
| regex-syntax | 0.8.5 | Apache-2.0 OR MIT |
| renderdoc-sys | 1.1.0 | Apache-2.0 OR MIT |
| ring | 0.17.14 | Apache-2.0 AND ISC |
| rtrb | 0.2.3 | Apache-2.0 OR MIT |
| rustc-demangle | 0.1.24 | Apache-2.0 OR MIT |
| rustc-hash | 1.1.0 | Apache-2.0 OR MIT |
| rustc-hash | 2.1.1 | Apache-2.0 OR MIT |
| rustfft | 6.4.0 | Apache-2.0 OR MIT |
| rustix | 0.38.44 | Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT |
| rustix | 1.1.7 | Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT |
| rustls | 0.23.49 | Apache-2.0 OR ISC OR MIT |
| rustls-pki-types | 1.16.0 | Apache-2.0 OR MIT |
| rustls-webpki | 0.103.17 | ISC |
| rustversion | 1.0.21 | Apache-2.0 OR MIT |
| ryu | 1.0.20 | Apache-2.0 OR BSL-1.0 |
| same-file | 1.0.6 | MIT OR Unlicense |
| scoped-tls | 1.0.1 | Apache-2.0 OR MIT |
| scopeguard | 1.2.0 | Apache-2.0 OR MIT |
| serde | 1.0.230 | Apache-2.0 OR MIT |
| serde_core | 1.0.230 | Apache-2.0 OR MIT |
| serde_derive | 1.0.230 | Apache-2.0 OR MIT |
| serde_json | 1.0.140 | Apache-2.0 OR MIT |
| serde_spanned | 1.1.3 | Apache-2.0 OR MIT |
| shlex | 1.3.0 | Apache-2.0 OR MIT |
| signal-hook | 0.3.18 | Apache-2.0 OR MIT |
| signal-hook-registry | 1.4.9 | Apache-2.0 OR MIT |
| simd-adler32 | 0.3.10 | MIT |
| slab | 0.4.9 | MIT |
| slotmap | 1.0.7 | Zlib |
| smallvec | 1.15.1 | Apache-2.0 OR MIT |
| smithay-client-toolkit | 0.19.2 | MIT |
| smithay-client-toolkit | 0.20.0 | MIT |
| smithay-clipboard | 0.7.3 | MIT |
| smol_str | 0.2.2 | Apache-2.0 OR MIT |
| spirv | 0.3.0+sdk-1.3.268.0 | Apache-2.0 |
| stable_deref_trait | 1.2.1 | Apache-2.0 OR MIT |
| static_assertions | 1.1.0 | Apache-2.0 OR MIT |
| strength_reduce | 0.2.4 | Apache-2.0 OR MIT |
| strsim | 0.11.1 | MIT |
| strum | 0.26.3 | MIT |
| strum_macros | 0.26.4 | MIT |
| subtle | 2.6.1 | BSD-3-Clause |
| syn | 1.0.109 | Apache-2.0 OR MIT |
| syn | 2.0.101 | Apache-2.0 OR MIT |
| syn | 3.0.10 | Apache-2.0 OR MIT |
| synstructure | 0.13.2 | MIT |
| sysinfo | 0.35.2 | MIT |
| system-deps | 7.0.8 | Apache-2.0 OR MIT |
| target-lexicon | 0.13.5 | Apache-2.0 WITH LLVM-exception |
| termcolor | 1.4.1 | MIT OR Unlicense |
| terminal_size | 0.4.2 | Apache-2.0 OR MIT |
| thiserror | 1.0.69 | Apache-2.0 OR MIT |
| thiserror | 2.0.12 | Apache-2.0 OR MIT |
| thiserror-impl | 1.0.69 | Apache-2.0 OR MIT |
| thiserror-impl | 2.0.12 | Apache-2.0 OR MIT |
| tiff | 0.10.3 | MIT |
| time | 0.3.41 | Apache-2.0 OR MIT |
| time-core | 0.1.4 | Apache-2.0 OR MIT |
| time-macros | 0.2.22 | Apache-2.0 OR MIT |
| tinystr | 0.8.2 | Unicode-3.0 |
| toml | 1.2.3+spec-1.1.0 | Apache-2.0 OR MIT |
| toml_datetime | 0.6.11 | Apache-2.0 OR MIT |
| toml_datetime | 1.1.3+spec-1.1.0 | Apache-2.0 OR MIT |
| toml_edit | 0.22.27 | Apache-2.0 OR MIT |
| toml_parser | 1.1.7+spec-1.1.0 | Apache-2.0 OR MIT |
| toml_writer | 1.2.0+spec-1.1.0 | Apache-2.0 OR MIT |
| tracing | 0.1.41 | MIT |
| tracing-core | 0.1.34 | MIT |
| transpose | 0.2.3 | Apache-2.0 OR MIT |
| ttf-parser | 0.25.1 | Apache-2.0 OR MIT |
| type-map | 0.5.1 | Apache-2.0 OR MIT |
| unicode-ident | 1.0.18 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| unicode-segmentation | 1.12.0 | Apache-2.0 OR MIT |
| unicode-width | 0.1.14 | Apache-2.0 OR MIT |
| unicode-width | 0.2.3 | Apache-2.0 OR MIT |
| unicode-xid | 0.2.6 | Apache-2.0 OR MIT |
| untrusted | 0.9.0 | ISC |
| ureq | 2.12.1 | Apache-2.0 OR MIT |
| url | 2.5.4 | Apache-2.0 OR MIT |
| utf8_iter | 1.1.0 | Apache-2.0 OR MIT |
| utf8parse | 0.2.2 | Apache-2.0 OR MIT |
| utf_types | 1.0.0 | Apache-2.0 OR MIT |
| uuid | 0.8.2 | Apache-2.0 OR MIT |
| version-compare | 0.2.2 | MIT |
| version_check | 0.9.5 | Apache-2.0 OR MIT |
| walkdir | 2.5.0 | MIT OR Unlicense |
| wasi | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT |
| wasip2 | 1.0.4+wasi-0.2.12 | Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT |
| wasm-bindgen | 0.2.100 | Apache-2.0 OR MIT |
| wasm-bindgen-backend | 0.2.100 | Apache-2.0 OR MIT |
| wasm-bindgen-futures | 0.4.50 | Apache-2.0 OR MIT |
| wasm-bindgen-macro | 0.2.100 | Apache-2.0 OR MIT |
| wasm-bindgen-macro-support | 0.2.100 | Apache-2.0 OR MIT |
| wasm-bindgen-shared | 0.2.100 | Apache-2.0 OR MIT |
| wayland-backend | 0.3.12 | MIT |
| wayland-client | 0.31.12 | MIT |
| wayland-csd-frame | 0.3.0 | MIT |
| wayland-cursor | 0.31.12 | MIT |
| wayland-protocols | 0.32.10 | MIT |
| wayland-protocols-experimental | 20250721.0.1 | MIT |
| wayland-protocols-misc | 0.3.10 | MIT |
| wayland-protocols-plasma | 0.3.10 | MIT |
| wayland-protocols-wlr | 0.3.10 | MIT |
| wayland-scanner | 0.31.11 | MIT |
| wayland-sys | 0.31.8 | MIT |
| web-sys | 0.3.77 | Apache-2.0 OR MIT |
| web-time | 1.1.0 | Apache-2.0 OR MIT |
| webbrowser | 1.0.5 | Apache-2.0 OR MIT |
| webpki-roots | 0.26.11 | CDLA-Permissive-2.0 |
| webpki-roots | 1.0.12 | CDLA-Permissive-2.0 |
| weezl | 0.1.12 | Apache-2.0 OR MIT |
| wgpu | 24.0.5 | Apache-2.0 OR MIT |
| wgpu-core | 24.0.5 | Apache-2.0 OR MIT |
| wgpu-hal | 24.0.4 | Apache-2.0 OR MIT |
| wgpu-types | 24.0.0 | Apache-2.0 OR MIT |
| widestring | 1.2.0 | Apache-2.0 OR MIT |
| winapi | 0.3.9 | Apache-2.0 OR MIT |
| winapi-i686-pc-windows-gnu | 0.4.0 | Apache-2.0 OR MIT |
| winapi-util | 0.1.11 | MIT OR Unlicense |
| winapi-x86_64-pc-windows-gnu | 0.4.0 | Apache-2.0 OR MIT |
| windows | 0.43.0 | Apache-2.0 OR MIT |
| windows | 0.44.0 | Apache-2.0 OR MIT |
| windows | 0.54.0 | Apache-2.0 OR MIT |
| windows | 0.58.0 | Apache-2.0 OR MIT |
| windows | 0.61.3 | Apache-2.0 OR MIT |
| windows-collections | 0.2.0 | Apache-2.0 OR MIT |
| windows-core | 0.54.0 | Apache-2.0 OR MIT |
| windows-core | 0.58.0 | Apache-2.0 OR MIT |
| windows-core | 0.61.2 | Apache-2.0 OR MIT |
| windows-future | 0.2.1 | Apache-2.0 OR MIT |
| windows-implement | 0.58.0 | Apache-2.0 OR MIT |
| windows-implement | 0.60.0 | Apache-2.0 OR MIT |
| windows-interface | 0.58.0 | Apache-2.0 OR MIT |
| windows-interface | 0.59.1 | Apache-2.0 OR MIT |
| windows-link | 0.1.3 | Apache-2.0 OR MIT |
| windows-link | 0.2.1 | Apache-2.0 OR MIT |
| windows-numerics | 0.2.0 | Apache-2.0 OR MIT |
| windows-result | 0.1.2 | Apache-2.0 OR MIT |
| windows-result | 0.2.0 | Apache-2.0 OR MIT |
| windows-result | 0.3.4 | Apache-2.0 OR MIT |
| windows-strings | 0.1.0 | Apache-2.0 OR MIT |
| windows-strings | 0.4.2 | Apache-2.0 OR MIT |
| windows-sys | 0.45.0 | Apache-2.0 OR MIT |
| windows-sys | 0.48.0 | Apache-2.0 OR MIT |
| windows-sys | 0.52.0 | Apache-2.0 OR MIT |
| windows-sys | 0.59.0 | Apache-2.0 OR MIT |
| windows-sys | 0.61.2 | Apache-2.0 OR MIT |
| windows-targets | 0.42.2 | Apache-2.0 OR MIT |
| windows-targets | 0.48.5 | Apache-2.0 OR MIT |
| windows-targets | 0.52.6 | Apache-2.0 OR MIT |
| windows-targets | 0.53.5 | Apache-2.0 OR MIT |
| windows-threading | 0.1.0 | Apache-2.0 OR MIT |
| windows_aarch64_gnullvm | 0.42.2 | Apache-2.0 OR MIT |
| windows_aarch64_gnullvm | 0.48.5 | Apache-2.0 OR MIT |
| windows_aarch64_gnullvm | 0.52.6 | Apache-2.0 OR MIT |
| windows_aarch64_gnullvm | 0.53.1 | Apache-2.0 OR MIT |
| windows_aarch64_msvc | 0.42.2 | Apache-2.0 OR MIT |
| windows_aarch64_msvc | 0.48.5 | Apache-2.0 OR MIT |
| windows_aarch64_msvc | 0.52.6 | Apache-2.0 OR MIT |
| windows_aarch64_msvc | 0.53.1 | Apache-2.0 OR MIT |
| windows_i686_gnu | 0.42.2 | Apache-2.0 OR MIT |
| windows_i686_gnu | 0.48.5 | Apache-2.0 OR MIT |
| windows_i686_gnu | 0.52.6 | Apache-2.0 OR MIT |
| windows_i686_gnu | 0.53.1 | Apache-2.0 OR MIT |
| windows_i686_gnullvm | 0.52.6 | Apache-2.0 OR MIT |
| windows_i686_gnullvm | 0.53.1 | Apache-2.0 OR MIT |
| windows_i686_msvc | 0.42.2 | Apache-2.0 OR MIT |
| windows_i686_msvc | 0.48.5 | Apache-2.0 OR MIT |
| windows_i686_msvc | 0.52.6 | Apache-2.0 OR MIT |
| windows_i686_msvc | 0.53.1 | Apache-2.0 OR MIT |
| windows_x86_64_gnu | 0.42.2 | Apache-2.0 OR MIT |
| windows_x86_64_gnu | 0.48.5 | Apache-2.0 OR MIT |
| windows_x86_64_gnu | 0.52.6 | Apache-2.0 OR MIT |
| windows_x86_64_gnu | 0.53.1 | Apache-2.0 OR MIT |
| windows_x86_64_gnullvm | 0.42.2 | Apache-2.0 OR MIT |
| windows_x86_64_gnullvm | 0.48.5 | Apache-2.0 OR MIT |
| windows_x86_64_gnullvm | 0.52.6 | Apache-2.0 OR MIT |
| windows_x86_64_gnullvm | 0.53.1 | Apache-2.0 OR MIT |
| windows_x86_64_msvc | 0.42.2 | Apache-2.0 OR MIT |
| windows_x86_64_msvc | 0.48.5 | Apache-2.0 OR MIT |
| windows_x86_64_msvc | 0.52.6 | Apache-2.0 OR MIT |
| windows_x86_64_msvc | 0.53.1 | Apache-2.0 OR MIT |
| winit | 0.30.13 | Apache-2.0 |
| winnow | 0.7.15 | MIT |
| winnow | 1.0.5 | MIT |
| wit-bindgen | 0.57.1 | Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT |
| writeable | 0.6.4 | Unicode-3.0 |
| x11 | 2.21.0 | MIT |
| x11-clipboard | 0.9.3 | MIT |
| x11-dl | 2.21.0 | MIT |
| x11rb | 0.13.1 | Apache-2.0 OR MIT |
| x11rb-protocol | 0.13.1 | Apache-2.0 OR MIT |
| xcursor | 0.3.12 | MIT |
| xkbcommon-dl | 0.4.2 | MIT |
| xkeysym | 0.2.1 | Apache-2.0 OR MIT OR Zlib |
| xml-rs | 0.8.29 | MIT |
| yoke | 0.8.1 | Unicode-3.0 |
| yoke-derive | 0.8.1 | Unicode-3.0 |
| zerocopy | 0.8.25 | Apache-2.0 OR BSD-2-Clause OR MIT |
| zerocopy-derive | 0.8.25 | Apache-2.0 OR BSD-2-Clause OR MIT |
| zerofrom | 0.1.8 | Unicode-3.0 |
| zerofrom-derive | 0.1.6 | Unicode-3.0 |
| zeroize | 1.9.2 | Apache-2.0 OR MIT |
| zerotrie | 0.2.3 | Unicode-3.0 |
| zerovec | 0.11.5 | Unicode-3.0 |
| zerovec-derive | 0.11.2 | Unicode-3.0 |
| zlib-rs | 0.6.10 | Zlib |
| zune-core | 0.4.12 | Apache-2.0 OR MIT OR Zlib |
| zune-jpeg | 0.4.21 | Apache-2.0 OR MIT OR Zlib |
