# Cathedral

A vintage cathedral-style HD Radio (NRSC-5) and FM receiver for the desktop.
The whole window is one radio: a walnut cabinet with an ivory dial, a
"Cathedral" script nameplate, incandescent preset keys, and a lower pane that
shows the spectrum while you tune and switches to album art plus Weather,
Traffic and Spectrum tabs once HD locks.

<p align="center">
  <img src="docs/cathedral-fm.png" width="380" alt="Cathedral tuned to an analog FM station, with the spectrum and waterfall">
  &nbsp;
  <img src="docs/cathedral-hd.png" width="380" alt="Cathedral locked on an HD Radio station, with album art and the Spectrum tab">
</p>

<p align="center">
  <img src="docs/cathedral-black.png" width="380" alt="Cathedral with the wood turned off: black cabinet, grey speaker cloth and dark panel">
  <br>
  <em>Prefer it black? Turn the wood off in Settings → Display → Cabinet.</em>
</p>

Works with RTL-SDR and SDRplay receivers on Windows (Linux packaging is
inherited and not yet tested).

## Using it

- Click or drag the dial to tune; the mouse wheel steps 0.2 MHz.
- Seek and Tune buttons step through the band; Seek stops on real carriers.
- Presets A-F: click to tune, right-click to save the current station.
- FM / HD1-HD4 lamps choose analog FM or an HD subchannel, switching live.
- Volume knob: drag or scroll; double-click to mute.
- Click the nameplate for Settings and About.

## Credits and license

Cathedral is based on [NRSC5 Studio](https://github.com/LTCAshraven/nrsc5-studio)
by LTCAshraven, which provides the SDR input, HD Radio decoding, audio, maps
and settings. Its original README is kept in
[docs/NRSC5-STUDIO-README.md](docs/NRSC5-STUDIO-README.md).

- Cathedral and NRSC5 Studio source: MIT, see [LICENSE](LICENSE).
- HD Radio decoding uses [nrsc5](https://github.com/theori-io/nrsc5), GPL-3.0;
  see [COPYING.GPL-3.0](COPYING.GPL-3.0) and
  [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
- Bundled fonts: Gelasio (SIL Open Font License 1.1) and Yellowtail
  (Apache License 2.0); see [res/fonts](res/fonts/README.md).

HD Radio is a registered trademark of Xperi Corporation. Cathedral is an
independent project and is not affiliated with Xperi or with NRSC5 Studio.
