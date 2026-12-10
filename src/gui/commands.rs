//! Commands the radio face sends to the app (one-way UI flow:
//! AppState -> view -> UiCommand -> App::handle_command).

use crate::config::{GainMode, Preset, SdrTransport};

#[derive(Debug, Clone)]
pub enum UiCommand {
    Start,
    Stop,
    TuneMhz(f32),
    SelectProgram(u32),
    /// Show / hide the HD5..HD8 row of the program selector.
    /// Persisted via `AppConfig::show_hd5_hd8`.
    SetShowHd5Hd8(bool),
    /// Set how many preset slots the Tuner panel renders. Clamped
    /// to 1..=48 at apply time. Persisted via
    /// `AppConfig::preset_slot_count`.
    SetPresetSlotCount(u32),
    SavePreset(usize),
    RecallPreset(usize),
    /// Commit a full preset edit (name, frequency, subchannel) for a slot.
    SetPreset(usize, Preset),
    /// Clear/forget the preset at the given slot.
    ClearPreset(usize),
    /// Set the per-process audio output volume (0.0..=1.0).
    SetVolume(f32),
    /// Toggle / set mute state for the per-process audio session.
    SetMute(bool),
    /// Set the maximum number of album-art tiles shown in the Collage tab.
    /// Snapped server-side to a power of two in [1, 512].
    SetCollageTileCap(u32),
    /// Drop every entry from the rolling album-art collage. Wipes the
    /// in-memory history, persisted manifest, and on-disk image cache.
    ClearCollage,
    /// Permanently block the album-art image with the given content hash.
    /// Removes it from the collage immediately and prevents any future
    /// re-appearance regardless of the LOT filename.
    BlockCover(u64),
    /// Clear the persistent album-art block list so all previously-blocked
    /// images can appear again on next arrival.
    ClearArtBlocklist,
    /// Toggle Linux fallback behavior for collage tile right-click blocking
    /// when the context-menu popup is suppressed by the host compositor.
    SetCollageSecondaryClickFallback(bool),
    /// Toggle issuing a single Start automatically when the app launches.
    SetAutoStartOnLaunch(bool),
    /// Write the current play log to a CSV file. App resolves the path and
    /// surfaces it through `AppState::log_export_status`.
    ExportLogCsv,
    /// Drop every entry from the in-memory play log and persist the
    /// empty state to disk.
    ClearLog,
    /// Update the rolling-window retention (in hours) for the play log
    /// and persist the new value to config. Value is clamped to the
    /// supported range on apply.
    SetPlayLogRetention(u32),
    /// Switch tuner gain control mode (Auto / Manual / HardwareAgc).
    /// Persisted to config; takes effect on the next piped Start.
    SetGainMode(GainMode),
    /// Set the manual tuner gain in tenths of dB. Snapped to the nearest
    /// R820T2 step at apply time. Persisted to config; takes effect on
    /// the next piped Start.
    SetManualGainTenths(i32),
    /// Enable or disable the experimental analog-FM fallback path.
    /// Persisted via `AppConfig::analog_fallback_enabled` and applied on
    /// the next piped Start.
    SetAnalogFallbackMode(crate::config::AnalogFallbackMode),
    SetAnalogFallbackStereo(bool),
    SetAnalogFallbackRdsEnabled(bool),
    /// v0.6.0 — override the amplitude pre-stage RMS target (dBFS).
    /// `None` clears the override and reverts to the per-device profile
    /// default. `Some(x)` is clamped to [−30, −10] on apply. Takes
    /// effect on the next cold-start tune (cache-miss path); cache hits
    /// skip AmpProbe entirely so the override is irrelevant there.
    /// Persisted via `AppConfig::agc_amp_target_dbfs_override`.
    SetAgcAmpTargetDbfs(Option<f32>),
    /// Re-enumerate attached SoapySDR devices and refresh the device
    /// picker list shown in the SDR Settings modal. Triggered by the
    /// "Refresh" button there and once when the modal is first opened.
    RefreshSdrDevices,
    /// Apply a user-chosen device from the SDR Settings modal. The
    /// payload is the full SoapySDR args string (e.g.
    /// `"driver=rtlsdr,device=1"`). Persisted to config and applied on
    /// the next piped Start.
    SelectSdrDevice {
        driver: String,
        device_args: String,
    },
    /// Set a per-element manual gain (dB) for the currently configured
    /// device. The element name is whatever the device exposes
    /// (`TUNER` for RTL-SDR, `IFGR`/`RFGR` for SDRplay, `LNA`/`VGA`/`AMP`
    /// for HackRF). Persisted into `AppConfig.sdr.gains` and applied to
    /// the live SDR if a piped stream is running.
    SetSdrGainElement {
        element: String,
        value_db: f64,
    },
    /// Set the SoapySDR frequency-correction PPM for the active device.
    /// Persisted; applied mid-stream when possible (RTL-SDR supports
    /// runtime PPM; SDRplay does not — the call no-ops there).
    SetSdrFreqCorrectionPpm(f64),
    /// Pick which antenna input the SDR uses. The payload is the
    /// Soapy antenna name as returned by `Sdr::antennas()` (e.g.
    /// `"Tuner 1 50ohm"` on RSPduo). Persisted into
    /// `AppConfig.sdr.antenna`; takes effect by restarting the
    /// active stream (antenna switching is not hot-swappable on
    /// every driver, and a clean restart is the simplest path that
    /// works across the supported set). When no stream is running
    /// the change just lands in config and applies on the next Start.
    SetSdrAntenna(String),
    /// Reset everything in the `[sdr]` config section back to default
    /// (`driver=rtlsdr`, empty args, 0 PPM, no gain overrides). The SDR
    /// Settings modal's "Reset to defaults" button.
    ResetSdrConfig,
    /// Switch which transport feeds the in-process piped pipeline.
    /// Picks local SoapySDR, SoapyRemote, or a native rtl_tcp client.
    /// Persisted to `AppConfig.sdr.transport`; applied on next Start.
    SelectSdrTransport(SdrTransport),
    /// Update the host string used by `SoapyRemote` / `RtlTcpRemote`
    /// transports. Trimmed and persisted; ignored when transport is
    /// `LocalSoapy`.
    SetSdrRemoteHost(String),
    /// Update the port used by `SoapyRemote` / `RtlTcpRemote`
    /// transports. Persisted; ignored when transport is `LocalSoapy`.
    SetSdrRemotePort(u16),
    /// Update the trailing args string appended to `SoapyRemote`
    /// connections (power-user override). Empty string clears the
    /// field. Ignored for non-SoapyRemote transports.
    SetSdrRemoteExtraArgs(String),
    /// Enable/disable spectrum-line smoothing in the Spectrum panel.
    SetSpectrumSmoothingEnabled(bool),
    /// Set spectrum-line smoothing EMA alpha (0.1..=1.0, 0.1 steps).
    SetSpectrumSmoothingAlpha(f32),
    /// Show the SDR Settings modal.
    ShowSdrSettings,
    /// Hide the SDR Settings modal.
    HideSdrSettings,
    /// Show the About dialog.
    ShowAbout,
    /// Hide the About dialog.
    HideAbout,
    /// Phase 3 of the v0.4.0 AGC overhaul — wipe the persisted
    /// per-frequency gain cache. Fired by the Tools/hamburger menu's
    /// "Clear gain cache…" entry. The handler shows no confirmation
    /// dialog (cache is regenerated automatically by future tunes);
    /// the menu entry text itself already calls out the consequence
    /// ("…" suffix per the agent-UI convention).
    ClearGainCache,
    /// Forget the saved gain for the tuned station and retune, so the
    /// automatic gain search runs again from scratch.
    RerunAutoGain,
    /// Show / hide RDS text on the spectrum status line.
    SetShowRdsOnSpectrum(bool),
    /// Walnut wood grain on the control panel on / off.
    SetWoodPanel(bool),
    /// All-walnut cabinet front on / off.
    SetWoodCabinet(bool),
    /// Phase 4 — start an Opus recording locked to the currently
    /// selected program (i.e. `app_state.selected_program`). The
    /// recording target stays on that subchannel even if the user
    /// later swaps the active speaker, so they can listen to HD2 talk
    /// while recording HD1 music or vice versa. No-op when a
    /// recording is already in progress — the dock disables the
    /// button in that case.
    StartRecording,
    /// Phase 4 — stop the active recording, flush + close the .opus
    /// file, and surface the saved path in the status line. Idempotent
    /// when no recording is active.
    StopRecording,
    /// Switch the recording mode (Off / On). Persisted via
    /// `AppConfig::recording_mode`. Doesn't stop an in-progress
    /// recording — the new mode applies to the next StartRecording.
    // Kept: the App handles this command (see app.rs), but the dock
    // doesn't currently emit it — the recording-mode selector is
    // unwired, so the build flags the variant as never constructed.
    #[allow(dead_code)]
    SetRecordingMode(crate::config::RecordingMode),
    /// Set the per-file rotation cap in minutes. Snapped server-side
    /// to [1, 240]. Persisted; applies to the next file rotation.
    SetRecordingMaxMinutes(u32),
    /// Toggle the "per-station subfolder" layout for new recordings.
    /// Persisted; applies to the next StartRecording.
    SetRecordingSubfolderPerStation(bool),
    /// Set a custom output directory for new recordings. `None`
    /// reverts to `paths::default_recording_dir()`. Persisted.
    SetRecordingDir(Option<String>),
}
