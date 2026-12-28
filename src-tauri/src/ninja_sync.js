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
  let sent = false, scanning = false, shown = false;
  let before, completed, outcome, copyAt, exportAt, manualOnly = false;
  let attempts = 0, pending = 0, rejected = false, triedLink = false;
  const text = el => (el?.textContent || "").replace(/\s+/g, " ").trim();
  const controls = selector => [...document.querySelectorAll(selector)].filter(el =>
    el.getClientRects().length && getComputedStyle(el).visibility !== "hidden");
  const label = el => text(el) || el.getAttribute("aria-label") || el.title || "";
  const named = (el, pattern) => [text(el), el.innerText, el.getAttribute("aria-label"), el.title]
    .some(s => s && pattern.test(s.replace(/\s+/g, " ").trim()));
  const copyName = /^copy\s*(?:to )?(?:pob2?|path of building(?: 2)?)(?:\s*code)?$/i;
  const openName = /^open in (?:pob2?|path of building(?: 2)?)$/i;
  function exportControls() {
    const actions = "button,a,[role=button],[tabindex]";
    // Include plain labels in clickable wrappers. Resolve child icons and
    // labels to one control, without following a link or clicking a parent form.
    const matches = new Set();
    for (const el of document.querySelectorAll(actions + ",div,span")) {
      if (el.matches?.("div,span") && !el.matches(actions)) {
        // A non-button wrapper can contain an icon and a direct text node.
        // Skip large ancestors and tooltip containers around the same label.
        if (![...el.childNodes].some(n => n.nodeType === 3 && /copy/i.test(n.nodeValue))) continue;
        if (!copyName.test(el.innerText?.trim() || text(el))) continue;
      } else if (!named(el, copyName)) continue;
      const control = el.closest?.(actions) || el;
      if (control.closest?.("a[href]:not([href='']):not([href^='#']),:disabled,[aria-disabled=true]") ||
          !el.getClientRects().length || getComputedStyle(el).visibility === "hidden" || disabled(control)) continue;
      matches.add(control);
    }
    return [...matches];
  }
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

  function candidates(includeMarkup = true) {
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
    if (!includeMarkup) return [...found];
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
          return /<PathOfBuilding2[\s>]/.test(xml) && /<Build\s/.test(xml) && xml.includes("</PathOfBuilding2>");
        } catch {}
      }
    } catch {}
    return false;
  }

  // Only process outgoing page data. Never request clipboard read permission.
  const exportTimeout = 12500;
  const automatic = () => target() && !manualOnly && copyAt && Date.now() - exportAt <= exportTimeout;
  async function capture(value, kind) {
    pending++;
    try {
      const code = String(await value).trim();
      if (sent || !target()) return;
      if (await valid(code)) send(kind, code);
      else rejected = true;
    } catch { rejected = true; }
    finally { pending--; }
  }
  function hook(object, key, wrap) {
    try {
      const original = object[key].bind(object);
      Object.defineProperty(object, key, {configurable:true, writable:true, value:wrap(original)});
      return true;
    } catch { return false; }
  }
  const clipboard = navigator.clipboard;
  const textHook = hook(clipboard, "writeText", write => value => {
    if (automatic()) return capture(value, outcome);
    if (!sent && target() && shown) return Promise.all([write(value),capture(value, "manual")]).then(() => {});
    return write(value);
  });
  const itemHook = hook(clipboard, "write", write => items => {
    if (!automatic()) return write(items);
    const plain = items.filter(item => item.types.includes("text/plain"));
    if (plain.length !== 1) return Promise.resolve();
    return capture(plain[0].getType("text/plain").then(blob =>
      blob.size <= 153580 ? blob.text() : ""), outcome);
  });
  // Legacy copy helpers select a temporary textarea or span, then remove it
  // synchronously. Take the selection before the element disappears.
  const legacyHook = hook(document, "execCommand", exec => (command, ...args) => {
    if (!automatic() || !/^copy$/i.test(command)) return exec(command, ...args);
    const field = document.activeElement;
    const selection = field?.matches("textarea,input[type=text],input:not([type])")
      ? field.value.slice(field.selectionStart, field.selectionEnd)
      : document.getSelection()?.toString();
    if (!selection) return false;
    void capture(selection, outcome);
    return true;
  });
  const copyHook = (textHook || itemHook || legacyHook) &&
    (!clipboard?.writeText || textHook) && (!clipboard?.write || itemHook) && (!document.execCommand || legacyHook);

  // Resolve only the page's explicit PoB2 export link. Do not launch a
  // protocol handler, follow redirects, or send account credentials.
  function exportLinks() {
    return [...new Set(controls("a[href]").filter(el => named(el, openName) || named(el, copyName))
      .map(el => /^(?:pob2:\/\/poeninja\/|https:\/\/poe\.ninja\/poe2\/pob\/|\/poe2\/pob\/)([\w-]{1,128})\/?$/i
        .exec(el.getAttribute("href"))?.[1]).filter(Boolean))];
  }
  async function fromLink(id) {
    triedLink = true;
    try {
      const response = await fetch(location.origin + "/poe2/pob/raw/" + id, {
        mode:"same-origin", credentials:"omit", redirect:"error", cache:"no-store", referrerPolicy:"no-referrer",
        signal:AbortSignal.timeout(4500)
      });
      if (!response.ok) return;
      const reader = response.body.getReader();
      const decoder = new TextDecoder();
      let code = "", size = 0;
      while (true) {
        const {value, done} = await reader.read();
        if (done) break;
        size += value.byteLength;
        if (size > 153580) return reader.cancel();
        code += decoder.decode(value, {stream:true});
      }
      const current = exportLinks();
      if (target() && current.length === 1 && current[0] === id) await capture(code + decoder.decode(), outcome);
    } catch { /* The page's own copy action can still provide the export. */ }
  }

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
      const copy = exportControls();
      const links = exportLinks();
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
      if (!refresh && !copy.length && !links.length && controls("a,button").some(el => /^(?:sign in|log ?in)(?: with path of exile)?$/i.test(label(el))))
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
      exportAt ??= now;
      if (now - exportAt > exportTimeout) return send(rejected ? "invalid" : attempts ? "no_output" : "unavailable");
      if (pending) return;
      if (links.length > 1 || copy.length > 1) return send("ambiguous");
      if (links.length === 1 && !triedLink) return await fromLink(links[0]);
      const exports = [];
      // Initial page markup can contain pre-refresh gear. Prefer live controls.
      for (const value of candidates(!copy.length && !links.length)) {
        if (await valid(value)) exports.push(value);
      }
      if (exports.length === 1) return send(outcome, exports[0]);
      if (exports.length) return send("ambiguous");
      if (copy.length === 1 && attempts < 2 && (!copyAt || now - copyAt >= 4000) &&
          copyHook && target() && copy[0].isConnected !== false) {
        attempts++;
        copyAt = now;
        copy[0].click();
        return;
      }
      if (!shown && refresh && now - (copyAt ?? exportAt) >= 2000)
        reveal("Waiting for the character export. Retrying automatically…");
    } finally { scanning = false; }
  }
  const timer = setInterval(() => tick().catch(() => send("unavailable")), 300);
}
