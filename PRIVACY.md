# Privacy & GGG Terms of Service Safety

PoE Engine In-Game Upgrade Overlay is built strictly around Grinding Gear Games'
third-party tool guidelines and local-first privacy.

## What This Overlay NEVER Does
- **No memory reading or process injection:** Never reads PoE2 process memory,
  never hooks DirectX/Vulkan/OpenGL, and never injects DLLs into the game client.
- **No gameplay automation:** Never sends movement, skill, flask, trade whisper,
  or multi-action macro inputs. A single user hotkey triggers one standard
  `Ctrl+Alt+C` item copy, reads the clipboard text, scores it locally, and
  restores your previous clipboard contents.
- **No cookie or session-token scraping:** Never reads browser cookies and never
  asks for `POESESSID`.
- **No telemetry or tracking:** Item checks, character profiles, alts, and saved
  guides stay locally on your machine.

## Optional Network Requests (Strictly User-Triggered or Opt-In)
1. **Economy Cache (Layer 4):** Optional read-only GET requests to public
   `poe.ninja` / `poe2scout` pricing endpoints, cached locally on disk with TTL
   to minimize requests.
2. **On-Demand Trade2 Price Check (Layer 4):** Runs ONLY when you click "Price
   Check" (never automatically on hover). Sends a single rate-limited query to
   `https://www.pathofexile.com/api/trade2/search/poe2/{league}` respecting GGG's
   `X-Rate-Limit-*-State` headers, or opens a standard browser URL via B64Gzip
   query encoding.
3. **Optional Local Sync with PoEEngine-Trade:** Off by default. When enabled,
   listens strictly on `127.0.0.1` (loopback only) with a locally generated
   bearer token so the Chrome extension and desktop overlay can share imported
   build profiles and "Equipped" slot updates without leaving your machine.
4. **Read-Only `Client.txt` Watcher (Phase 2):** Opens PoE2's `Client.txt` log in
   read-only tail mode solely for level-up and zone-tier detection.
