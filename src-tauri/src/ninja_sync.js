// Injected only into this user-requested WebView. No Tauri or cookie access.
function syncCharacter({ nonce, path }) {
  if (window !== window.top || location.protocol !== "https:" ||
      !["poe.ninja", "www.poe.ninja"].includes(location.hostname)) return;
  const normalize = s => decodeURI(s).replace(/\/+$/, "");
  const target = () => normalize(location.pathname) === normalize(path);
  const started = Date.now();
  const storageKey = "pe-last-refresh";
  let requested = false;
  try { requested = sessionStorage.getItem(storageKey) === nonce; } catch {}
  let sent = false, scanning = false, shown = false, copyHook = false;
  let before, completed, outcome, copyAt, manualOnly = false;
  const text = el => (el?.textContent || "").replace(/\s+/g, " ").trim();
  const controls = selector => [...document.querySelectorAll(selector)].filter(el =>
    el.getClientRects().length && getComputedStyle(el).visibility !== "hidden");
  const label = el => text(el) || el.getAttribute("aria-label") || el.title || "";
  const disabled = el => el.disabled || el.getAttribute("aria-disabled") === "true" ||
    getComputedStyle(el).pointerEvents === "none" || getComputedStyle(el).cursor === "not-allowed";
  const busy = el => el && (el.getAttribute("aria-busy") === "true" ||
    /refreshing|fetching|loading/i.test(label(el)) || !!el.querySelector(".animate-spin,[aria-busy=true]"));
  const cooldown = el => el && (disabled(el) || /\d|cooldown|wait/i.test(label(el)));
  function reveal(message) {
    if (!shown) {
      shown = true;
      document.title = "PE_SHOW:" + nonce;
    }
    if (!document.body) return;
    let banner = document.getElementById("pe-overlay-import-banner");
    if (!banner) {
      banner = document.createElement("div");
      banner.id = "pe-overlay-import-banner";
      banner.style.cssText = "position:fixed;bottom:12px;left:12px;z-index:2147483647;pointer-events:none;background:#181614;color:#ffe1a3;padding:10px 14px;border:1px solid #97743c;border-radius:6px;font:14px Segoe UI,sans-serif";
      document.body.appendChild(banner);
    }
    banner.textContent = message;
  }

  function send(kind, value = "") {
    if (sent || !target()) return;
    const payload = kind + "|" + value;
    const count = Math.ceil(payload.length / 1200);
    if (count > 128) return reveal("Export too large. Try a pobb.in link.");
    sent = true;
    clearInterval(timer);
    // Title notifications can be coalesced by WebView2. Repeat missing frames
    // until the host receives a complete export and closes this window.
    function emit(pass) {
      for (let i = 0; i < count; i++) {
        setTimeout(() => {
          if (target()) document.title = "PE_POB:" + nonce + ":" + i + "/" + count + ":" +
            payload.slice(i * 1200, (i + 1) * 1200);
        }, i * 55);
      }
      if (pass < 4) setTimeout(() => emit(pass + 1), count * 55 + 450);
    }
    emit(0);
  }

  function candidates() {
    const found = new Set();
    function add(value) {
      const s = String(value || "").trim();
      if (found.size < 10 && s.length <= 153580 &&
          (/^https:\/\/(?:www\.)?pobb\.in\/[\w-]{4,32}(?:\/raw)?\/?(?:[?#].*)?$/i.test(s) ||
           /^[\w+/=-]{80,}$/.test(s))) found.add(s);
    }
    for (const el of document.querySelectorAll("input:not([type=password]),textarea,a[href*='pobb.in'],[data-clipboard-text],[data-pob],[data-code]")) {
      add(el.href);
      add(el.value);
      for (const key of ["data-clipboard-text", "data-pob", "data-code"]) add(el.getAttribute(key));
      if (!el.value) add(el.getAttribute("value"));
      if (!el.value && el.tagName !== "INPUT") add(text(el));
    }
    const html = document.documentElement.innerHTML;
    // An updated DOM value takes precedence over stale initial hydration data.
    if (!found.size) {
      for (const m of html.matchAll(/"(?:pobCode|pathOfBuildingCode|pobExport|exportCode)"\s*:\s*"([\w+/=-]{80,})"/gi)) add(m[1]);
    }
    if (!found.size) {
      for (const m of html.matchAll(/(?:^|[^A-Za-z0-9_+-])(e[NJ][A-Za-z0-9_-]{160,}={0,2})(?=$|[^A-Za-z0-9_+=-])/g)) add(m[1]);
    }
    if (!found.size) {
      for (const m of html.matchAll(/https:\/\/pobb\.in\/[\w-]{4,32}/gi)) add(m[0]);
    }
    return [...found];
  }

  async function valid(value) {
    if (/^https:\/\/(?:www\.)?pobb\.in\/[\w-]{4,32}(?:\/raw)?\/?(?:[?#].*)?$/i.test(value)) return true;
    if (value.length < 80 || value.length > 153580 || !/^[\w+/=-]+$/.test(value)) return false;
    try {
      const bin = atob(value.replace(/-/g, "+").replace(/_/g, "/"));
      const bytes = Uint8Array.from(bin, c => c.charCodeAt(0));
      for (const fmt of ["deflate", "deflate-raw", "gzip"]) {
        try {
          const reader = new Blob([bytes]).stream().pipeThrough(new DecompressionStream(fmt)).getReader();
          const decoder = new TextDecoder();
          let xml = "", size = 0;
          while (true) {
            const { value, done } = await reader.read();
            if (done) break;
            size += value.byteLength;
            if (size > 4_000_000) {
              await reader.cancel();
              return false;
            }
            xml += decoder.decode(value, {stream:true});
          }
          xml += decoder.decode();
          return xml.includes("<PathOfBuilding2>") && xml.includes("<Build ") && xml.includes("</PathOfBuilding2>");
        } catch {}
      }
    } catch {}
    return false;
  }

  // Capture an explicit Copy PoB on this page. Never read the system clipboard.
  try {
    const write = navigator.clipboard?.writeText?.bind(navigator.clipboard);
    const intercept = async value => {
      const code = String(value).trim();
      const automatic = copyAt && !manualOnly && Date.now() - copyAt < 2000;
      if (!sent && target()) {
        if (await valid(code)) send(automatic ? outcome : "manual", code);
        if (automatic) return;
      }
      return write(value);
    };
    if (write) {
      navigator.clipboard.writeText = intercept;
      copyHook = navigator.clipboard.writeText === intercept;
    }
  } catch {}

  function lastFetched() {
    const field = [...document.querySelectorAll("span,div,dt,label,p")].find(el =>
      !el.children.length && /^last fetched:?$/i.test(text(el)));
    return text(field?.parentElement).replace(/^last fetched:?\s*/i, "");
  }

  async function tick() {
    if (!document.body || sent || scanning) return;
    if (!target()) return reveal("Sign in if needed and return to the requested character.");
    scanning = true;
    try {
      const now = Date.now();
      const buttons = controls("button");
      const refresh = buttons.find(el => /^refresh(?: character)?(?:$|\s+(?:in\b|cooldown)|\s*[(\d])/i.test(label(el)) ||
        /^refreshing\b/i.test(label(el)));
      const copy = controls("button,a,[role=button]").filter(el =>
        /^copy (?:to )?pob2?(?: code)?$/i.test(label(el)) && !disabled(el));
      // An unsuccessful refresh must never overwrite saved gear automatically.
      // Keep the requested page open for an explicit export if one is available.
      const offerSnapshot = () => {
        if (!copy.length || !copyHook) return send("failed");
        manualOnly = true;
        reveal("Refresh not confirmed. Click Copy PoB code to sync the displayed gear, or close to cancel.");
      };
      if (manualOnly) return;
      const alerts = controls('[role=alert],.alert').map(text).join(" ");
      const limited = /cooldown|too many requests|(?:wait|try again in).*\d/i.test(alerts);
      if (/(?:refresh|fetch).*(?:failed|error)|(?:failed|unable) to (?:refresh|fetch)/i.test(alerts))
        return offerSnapshot();
      if (!refresh && !copy.length && controls("a,button").some(el => /^(?:sign in|log ?in)(?: with path of exile)?$/i.test(label(el))))
        return reveal("Sign in to poe.ninja to continue syncing.");
      if (document.readyState === "loading" || now - started < 650) return;
      if (!outcome) {
        if (!before && !requested && !limited) {
          if (!refresh && now - started < 2400) return;
          if (!refresh) outcome = "snapshot";
          else if (!busy(refresh) && cooldown(refresh)) outcome = "cooldown";
          else {
            before = { at: now, values: candidates(), fetched: lastFetched(), spinning: !!busy(refresh), disabled: false };
            if (!before.spinning) {
              try { sessionStorage.setItem(storageKey, nonce); } catch {}
              refresh.click();
            }
            return;
          }
        } else if (limited) outcome = "cooldown";
        else if (requested) {
          // A full navigation after the click reloads the script. Never click twice.
          if (now - started < 2000 || busy(refresh)) return;
          outcome = cooldown(refresh) ? "cooldown" : "snapshot";
        } else {
          const current = candidates();
          const changed = current.length && current.some(v => !before.values.includes(v));
          const fetched = lastFetched();
          if (busy(refresh)) before.spinning = true;
          else if (changed || (before.fetched && fetched && before.fetched !== fetched) ||
              (refresh && (before.spinning || (before.disabled && !disabled(refresh))))) {
            completed ??= now;
            if (now - completed >= 600) outcome = "fresh";
          } else if (cooldown(refresh)) {
            before.disabled = true;
            if (now - before.at > 3500) outcome = "cooldown";
          }
          if (!outcome && now - before.at > 12000) return offerSnapshot();
          if (!outcome) return;
        }
      }
      const exports = [];
      for (const value of candidates()) {
        if (await valid(value)) exports.push(value);
      }
      if (exports.length === 1) return send(outcome, exports[0]);
      if (!exports.length && copy.length === 1 && !copyAt && copyHook) {
        copyAt = now;
        copy[0].click();
        return;
      }
      if (now - (copyAt || started) >= 2500)
        reveal("Click Copy PoB on this character page to finish syncing.");
    } finally { scanning = false; }
  }
  const timer = setInterval(() => tick().catch(() => reveal("Click Copy PoB to finish syncing.")), 300);
}
