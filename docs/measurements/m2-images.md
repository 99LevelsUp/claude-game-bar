# What images cost

Measured in December 2026 with `cargo xtask measure`, a release build, 3 sessions for 60 s, with 2
events a second in each. The skin `test` has three images now. The skin `images`
(`crates/xtask/measure/images`) shows twelve pictures of 96 x 96 pixels, and ten times a second each of
them gets another width from 1 to 16 cells and one of them another file. That is more than a skin that
people use should do.

| Host and skin | CPU, % of one core | Private memory, mean | Private memory, peak | A frame without a build, mean / most |
|---|---:|---:|---:|---:|
| Windows x64, `test` | 1.0 to 1.6 | 6.3 MiB | 6.8 MiB | 0.6 / 20.8 ms |
| Windows x64, `images`, 120 x 5 cells | 1.2 to 1.5 | 5.9 MiB | 6.4 MiB | 0.5 / 1.5 ms |
| Windows x64, `images`, 200 x 40 cells | 1.5 to 1.9 | 6.5 MiB | 7.0 MiB | 0.9 / 10.2 ms |
| Raspberry Pi 5, `test` | 0.4 to 0.5 | 3.2 MiB | 3.3 MiB | 0.5 / 1.4 ms |
| Raspberry Pi 5, `images`, 120 x 5 cells | 0.7 | 2.2 MiB | 2.3 MiB | 0.5 / 1.4 ms |
| Raspberry Pi 5, `images`, 200 x 40 cells | 1.4 | 3.0 MiB | 3.3 MiB | 1.1 / 2.8 ms |

The means are those of the largest session. No frame was ready more than 100 ms after its time. An
earlier run of `test` on Windows took 1.6 to 1.8 % of a core. After the limits of images were changed
all was measured again and lay in the same ranges, but for `images` at 120 x 5 cells on the Raspberry
Pi with 0.8 % instead of 0.7 %.

- The skin `test` needs about as much as before it had images ([m1-skins.md](m1-skins.md)): 0.4 MiB
  more at the peak on Windows, 0.1 MiB on the Raspberry Pi.
- Images make the picking of glyphs the largest part of a frame: 0.2 to 0.6 ms of it.
- The number of sizes is small, so after some seconds most tiles come from memory. A picture that never
  repeats costs its conversion each time, in the image thread. On the Windows host that is about 0.3 ms
  for a mugshot of DOOM, about 24 x 30 pixels, in 24 x 16 cells, without reading the file. A larger
  file takes longer, for all of it is unpacked.
- The limits proposed after the skins were measured, 5 % and 8 MiB on Windows and 3 % and 4 MiB on the
  Raspberry Pi, hold with images too.

The binary on the Raspberry Pi was built with the Rust version that was there, not with the one that
`rust-toolchain.toml` names.
