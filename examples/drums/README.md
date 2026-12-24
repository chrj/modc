# Drum samples

These samples are recordings of real drums. All files except `kick.wav` come from [Virtuosity Drums](https://github.com/sfzinstruments/virtuosity_drums) by Versilian Studios and Karoryfer Samples, at commit `9f04cf9`. Austin McMahon played the kit at Virtuosity Musical Instruments in Boston.

The authors published the recordings under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/). You can use them for all purposes, and credit is not necessary. The files in this directory have the same license, not the MIT license of modc.

Each file is a mono mix of two to four microphone positions. The mix is shorter than the recording. The snares and the toms have a small quantity of distortion.

A recording is the file `Samples/<position>/<drum>/<position>_<take>.flac`.

| File | Take | Positions |
|---|---|---|
| `snare.wav` | `snare_center_vl34` | `snaremic`, `mid`, `oh`, `room` |
| `snare2.wav` | `snare_offcenter_vl33` | `snaremic`, `mid`, `oh`, `room` |
| `ghost.wav` | `snare_center_vl9` | `snaremic`, `mid`, `oh`, `room` |
| `hat.wav` | `hh_closed_vl4_rr1` | `snaremic`, `mid`, `oh` |
| `hat-soft.wav` | `hh_closed_vl2_rr2` | `snaremic`, `mid`, `oh` |
| `hat-open.wav` | `hh_open_vl4_rr1` | `snaremic`, `mid`, `oh` |
| `ride.wav` | `ride_ride_vl3_rr1` | `mid`, `oh`, `room` |
| `tom-high.wav` | `htom_center_vl15` | `mid`, `oh`, `room` |
| `tom-mid.wav` | `htom_center_vl14`, 3 semitones lower | `mid`, `oh`, `room` |
| `tom-low.wav` | `ltom_center_vl15` | `mid`, `oh`, `kickmic`, `room` |
| `crash.wav` | `crash_crash_vl3_rr1` | `mid`, `oh`, `room` |

The cowbell has different file names. `cowbell.wav` is a mix of `Samples/perc/<position>/cowbell/Cowbell1_Normal_v3_rr1_*.wav` for the positions `close`, `mid` and `oh`.

`kick.wav` comes from [Big Rusty Drums](https://github.com/sfzinstruments/karoryfer.big-rusty-drums) by Karoryfer Samples, at commit `f07ce00`, which also has the CC0 1.0 license. It is a mix of `Samples/kick_24/kick/<position>/k_vl14_rr1.flac` for the positions `kick`, `oh` and `sn`. An equalizer makes the lowest frequencies and the sound of the beater louder. The kick has more distortion than the other drums.
