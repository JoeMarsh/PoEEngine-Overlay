# Privacy & GGG Terms of Service Safety

PoE Engine In-Game Upgrade Overlay is built strictly around Grinding Gear Games'
third-party tool guidelines and local-first privacy.

## What This Overlay NEVER Does
- **No memory reading or process injection:** Never reads PoE2 process memory,
  never hooks DirectX/Vulkan/OpenGL, and never injects DLLs into the game client.
- **No passive item scans.** By default the overlay reads one fresh clipboard
  entry after Ctrl+Alt+C while PoE2 is in front. Windows sometimes reports no
  clipboard owner. Those entries are accepted, but entries owned by another
  process are rejected. Only item text is evaluated. **Check clip** reads the
  clipboard once on request. Optional OCR captures one region near the pointer
  per shortcut press and processes it locally.
- **No unattended input.** The extra copy button is off by default. When enabled,
  a Windows input hook handles your chosen button while PoE2 is in front. A
  physical press sends one Ctrl+Alt+C to the game. Holding it does not repeat.
  PoE2 replaces the clipboard with the copied item. The overlay logs no keystrokes.
- **No cookie or session-token scraping:** Never reads browser cookies and never
  asks for `POESESSID`.
- **No telemetry or tracking:** Item checks, character profiles, alts, and saved
  guides stay locally on your machine.

## Overlay updates

On Windows x86_64 builds with a configured update key, automatic updates are
on by default. About one minute after startup and every six hours while open,
the overlay requests the latest signed inventory from GitHub Releases. It
downloads a newer portable ZIP from GitHub and its release asset hosts.
GitHub receives ordinary HTTPS request information, including your IP address
and a fixed updater user agent. These requests include no game data, profile,
clipboard contents, account, device identifier, cookies or access tokens.
Turn off automatic downloads in **Characters & Settings → Overlay** to stop
automatic requests for this portable copy. A manual check still contacts GitHub.

## Other optional network requests
1. **Economy Cache (Layer 4):** Optional read-only GET requests to public
   `poe.ninja` / `poe2scout` pricing endpoints, cached locally on disk with TTL
   to minimize requests.
2. **On-Demand Trade2 Price Check (Layer 4):** Runs ONLY when you click "Price
   Check" (never automatically on hover). Sends a single rate-limited query to
   `https://www.pathofexile.com/api/trade2/search/poe2/{league}` respecting GGG's
   `X-Rate-Limit-*-State` headers, or opens a standard browser URL via B64Gzip
   query encoding.
3. **Experimental local bridge.** Off by default. When enabled, it listens on
   the loopback interface for local profile transfers and optional comparisons.
   Trade Copilot can send a build digest and individual item copies with the
   pairing token. Only matching exports and calculator revisions qualify.
   The bundled PoB2 helper receives the active export and item over private
   process pipes. No build or item is sent to a remote calculator. The extension and overlay
   keep separate profiles. You can manually copy a PoB2 code from the extension
   and paste it into the overlay's Import screen without enabling the bridge.

## Linked poe.ninja characters

Choosing **Import & Sync**, **Refresh & Sync** or **↻** opens the linked character
page in the Overlay's WebView2 session. The page can load its normal third-party
content. The Overlay requests a refresh when available, checks the export and
saves the URL with the local profile. If the export is a pobb.in link, the
Overlay retrieves it using the same path as a direct pobb.in import.
Sync can fetch a linked PoB2 export directly from poe.ninja without cookies
or capture the character page’s outgoing **Copy PoB** text without reading
the system clipboard. You may need to sign in directly in that window.
There is no scheduled character polling.

## Local campaign and game status

The overlay reads the last 256 KiB of PoE2’s `Client.txt` when it starts watching
the file to establish zone and character context. Only new lines trigger level
changes or campaign checks. It matches reward messages locally and saves
objective IDs by build in `state.json`. It also reads permanent reward nodes
from the active passive tree in imported builds or saved PoB2 codes. Manual
corrections stay in local WebView storage for each build or the guest checklist.
No log lines are saved by the overlay or sent to a service.
