(() => {
  const invoke = window.__TAURI__?.core?.invoke;
  const listen = window.__TAURI__?.event?.listen;

  let appState = null;
  let campaign = null;
  let currentVerdict = null;
  let pinnedCompare = null;
  let currentCraftPlan = null;
  let profileBusy = false;
  let ribbonSync = false;
  let statusTimer;
  const ninjaUrl = value => /^(?:https?:\/\/)?(?:www\.)?poe\.ninja\/.+\/character\//i.test(String(value || "").trim());
  let filterRevision = 0;
  let filterPreview = null;

  const $ = (id) => document.getElementById(id);

  function esc(s) {
    return String(s ?? "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function fmtPct(v) {
    const n = Number(v || 0);
    return `${n > 0 ? "+" : ""}${n.toFixed(1)}%`;
  }

  function clsSign(v) {
    const n = Number(v || 0);
    return n > 0.15 ? "pos" : n < -0.15 ? "neg" : "neu";
  }

  function setPrimaryView(mode) {
    if (mode !== "campaign" && $("campaign-review").open) $("campaign-review").close();
    for (const name of ["card", "campaign", "hub"]) {
      $(`btn-mode-${name}`).classList.toggle("active", name === mode);
      $(`view-${name}`).classList.toggle("active", name === mode);
    }
    if (invoke && mode !== "card") {
      invoke("set_hub_mode", { inHub: true }).catch(() => {});
    }
  }

  function setHubTab(tab) {
    setPrimaryView("hub");
    for (const name of ["weakest", "craft", "filter", "chars"]) {
      $(`hub-tab-${name}`).classList.toggle("active", name === tab);
      $(`hub-panel-${name}`).classList.toggle("active", name === tab);
    }
    if (tab === "filter") previewFilter();
  }

  function renderFilterSources(st) {
    const character = $("filter-character");
    const build = $("filter-build");
    const followActive = !appState || character.value === appState.activeBuildId;
    const characterId = followActive ? st.activeBuildId : character.value;
    const guideId = st.settings.activeGuideId;
    const buildId = guideId && (!appState || guideId !== appState.settings.activeGuideId)
      ? "guide:" + guideId : build.value;
    character.replaceChildren(new Option("None", ""));
    build.replaceChildren(new Option("None", ""));
    for (const g of st.guides) build.add(new Option(g.name, "guide:" + g.id));
    for (const p of st.profiles) {
      const label = `${p.name} (Lv ${p.level})`;
      character.add(new Option(label, p.id));
      build.add(new Option(label, "profile:" + p.id));
    }
    character.value = characterId;
    build.value = buildId;
    if (character.selectedIndex < 0) character.selectedIndex = 0;
    if (build.selectedIndex < 0) build.selectedIndex = 0;
    if ($("hub-panel-filter").classList.contains("active")) previewFilter();
  }

  async function previewFilter() {
    const revision = ++filterRevision;
    const status = $("filter-status");
    const build = $("filter-build").value;
    for (const select of [$("filter-character"), $("filter-build")]) {
      select.title = select.selectedOptions[0]?.text || "";
    }
    const options = {
      characterId: $("filter-character").value || null,
      build: build.startsWith("guide:") ? { guide: build.slice(6) }
        : build ? { profile: build.slice(8) } : null,
      similarRares: $("filter-similar").checked,
      hideLowArmour: $("filter-hide").checked,
    };
    filterPreview = null;
    $("filter-hide-note").hidden = !options.hideLowArmour;
    $("btn-save-filter").disabled = true;
    $("filter-result").hidden = true;
    if (!options.characterId && !options.build) {
      status.textContent = "Choose a source above or use Import to add a character or Target Guide.";
      return;
    }
    status.textContent = "Generating preview…";
    try {
      const preview = await invoke("preview_loot_filter", { options });
      if (revision !== filterRevision) return;
      const { buildBases, characterBases, similarCount, skipped, text, fileStem } = preview;
      const showGroup = (id, label, content) => {
        const group = $(id);
        group.hidden = !content;
        const heading = document.createElement("strong");
        heading.textContent = label;
        group.replaceChildren(heading, content);
      };
      showGroup("filter-targets", "Target build", buildBases.join(", "));
      showGroup("filter-equipped", "Character", characterBases.join(", "));
      showGroup("filter-rares", "Similar rares", similarCount
        ? `${similarCount} other bases of the same type and subtype with equal or higher level requirements.` : "");
      $("filter-skipped").hidden = skipped.length === 0;
      $("filter-skipped").textContent = "Unrecognized gear skipped · " + skipped.join(", ");
      $("filter-text").value = text;
      status.textContent = fileStem + ".filter";
      $("filter-result").hidden = false;
      filterPreview = { options, expectedText: text };
      $("btn-save-filter").disabled = false;
    } catch (err) {
      if (revision === filterRevision) status.textContent = String(err);
    }
  }

  async function saveFilter() {
    if (!filterPreview) return;
    const current = filterPreview;
    const status = $("filter-status");
    $("btn-save-filter").disabled = true;
    status.textContent = "Saving…";
    try {
      const path = await invoke("save_loot_filter", current);
      if (current === filterPreview) status.textContent = "Saved to " + path;
    } catch (err) {
      if (current === filterPreview) status.textContent = String(err);
    } finally {
      if (current === filterPreview) $("btn-save-filter").disabled = false;
    }
  }

  function updateCampaign() {
    const active = appState?.profiles.find(p => p.id === appState.activeBuildId);
    campaign?.update(appState?.gameStatus, active?.id, appState?.settings.league,
      active?.campaignRewards, appState?.loggedRewards);
  }

  function renderGameStatus(gs) {
    if (!gs) return;
    if (appState) appState.gameStatus = gs;
    updateCampaign();
    const pill = $("zone-pill");
    if (gs.currentArea) {
      pill.classList.remove("hidden");
      pill.textContent = `${gs.currentArea} (${gs.autoSimTier})`;
      pill.title = pill.textContent;
    }
    $("client-log-pill").textContent = gs.watching ? "Client.txt Active" : "Client.txt Not Found";
    $("client-log-pill").className = `pill ${gs.watching ? "pill-green" : "pill-muted"}`;
    const parts = [];
    if (gs.logPath) parts.push(`Watching: ${gs.logPath}`);
    else parts.push("No PoE2 Client.txt found yet (set custom path below if installed elsewhere).");
    if (gs.currentArea) parts.push(`Zone: ${gs.currentArea} [${gs.zoneKind} -> ${gs.autoSimTier}]`);
    if (gs.lastLevelUp) parts.push(`Last Level-Up: Lv ${gs.lastLevelUp}`);
    $("game-status-line").textContent = parts.join(" | ");
  }

  function renderWeakestSlots(slots) {
    const list = Array.isArray(slots) ? slots : [];
    $("weakest-count-pill").textContent = `${list.length} slots`;
    if (!list.length) {
      $("weakest-list").innerHTML = '<div class="layer-sub">Import a character build with equipped gear to rank upgrade headroom.</div>';
      return;
    }
    $("weakest-list").innerHTML = list
      .map(
        (s) => `
      <div class="row-item">
        <div style="min-width:0;flex:1;">
          <div><strong>${esc(s.slot)}</strong>: ${esc(s.name || s.base)} <span class="pill pill-muted">${s.headroom}</span></div>
          <div class="item-meta">${esc(s.reason)}${s.guideHint ? ` | ${esc(s.guideHint)}` : ""}</div>
          <div class="headroom-track"><div class="headroom-fill" style="width:${s.headroom}%"></div></div>
        </div>
        <div class="btn-row" style="flex:none;">
          <button class="btn btn-sm btn-gold" data-buy-url="${esc(s.buyUrl)}" title="${esc(s.buySummary)}">Search ↗</button>
          <button class="btn btn-sm btn-blue" data-craft-slot="${esc(s.slot)}" data-craft-cat="${esc(s.category)}">Craft</button>
          ${
            s.rarity !== "UNIQUE"
              ? `<button class="btn btn-sm btn-ghost" data-craft-raw="${esc(s.slot)}" title="Inspect crafting plan for currently equipped item">Finish</button>`
              : ""
          }
        </div>
      </div>`
      )
      .join("");
  }

  function renderCraftPlan(plan) {
    currentCraftPlan = plan;
    $("craft-empty").classList.add("hidden");
    $("craft-body").classList.remove("hidden");

    $("craft-title").textContent = plan.title;
    const vp = $("craft-verdict-pill");
    vp.textContent = plan.craftVerdict.replace(/_/g, " ");
    vp.className = `pill ${
      plan.craftVerdict === "FINISH_CRAFT" || plan.craftVerdict === "START_SCRATCH"
        ? "pill-green"
        : plan.craftVerdict === "STOP_AND_SELL"
        ? "pill-amber"
        : "pill-muted"
    }`;

    $("craft-base-line").textContent =
      `Base: ${plan.baseRecommendation} | Category: ${plan.category} | ` +
      `ilvl ${plan.itemLevel || "?"} (T1 target ilvl ${plan.recommendedIlvl}+)`;

    if (plan.ilvlWarning) {
      $("craft-ilvl-warn").classList.remove("hidden");
      $("craft-ilvl-warn").textContent = plan.ilvlWarning;
    } else {
      $("craft-ilvl-warn").classList.add("hidden");
    }

    if (plan.guaranteedGainSummary) {
      $("craft-guaranteed").classList.remove("hidden");
      $("craft-guaranteed").innerHTML = `<strong>Craft estimate</strong> ${esc(plan.guaranteedGainSummary)}`;
    } else {
      $("craft-guaranteed").classList.add("hidden");
    }

    const renderSlots = (arr) =>
      (arr || [])
        .map(
          (a) => `
        <div class="affix-slot ${esc(a.status)}">
          <div><strong>${a.side === "prefix" ? "P" : "S"}${a.index}</strong>${
            a.tier != null ? ` <span class="tier-tag ${a.tier === 1 ? "t1" : a.tier === 2 ? "t2" : ""}">T${a.tier}</span>` : ""
          } ${esc(a.status === "open" ? "OPEN" : a.affixName)}</div>
          <div class="item-meta">${esc(a.line)}</div>
        </div>`
        )
        .join("");

    $("craft-prefixes").closest(".affix-grid").hidden = !plan.prefixes.length && !plan.suffixes.length;
    $("craft-prefixes").innerHTML = renderSlots(plan.prefixes);
    $("craft-suffixes").innerHTML = renderSlots(plan.suffixes);

    $("craft-steps").innerHTML = (plan.steps || [])
      .map(
        (st) => `
      <div class="step-row">
        <div class="step-top">
          <span>${st.stepNum}. [${esc(st.action)}] ${esc(st.title)}</span>
          <span class="pill pill-muted">${esc(st.estCost)}</span>
        </div>
        <div class="item-meta">${esc(st.detail)}</div>
      </div>`
      )
      .join("");

    $("craft-odds").closest(".section-card").hidden = !plan.targetHitOdds?.length && plan.craftVerdict === "CHECK_ITEM";
    $("craft-cost-pill").textContent = `Est. Craft: ${plan.estCraftCostLabel}`;
    $("craft-odds").innerHTML = (plan.targetHitOdds || []).length
      ? plan.targetHitOdds
          .map(
            (o) => `
        <div class="row-item">
          <div>
            <strong>[${o.side === "prefix" ? "P" : "S"}] ${esc(o.targetText)}</strong>
            <div class="item-meta">T1 ilvl ${o.minIlvlT1} (${o.ilvlUnlocked ? "Unlocked" : "Locked"})${
              o.essenceHint ? ` | ${esc(o.essenceHint)}` : ""
            }</div>
          </div>
          <span class="pill ${o.top2TierHitPct >= 4 ? "pill-green" : "pill-muted"}">${o.anyTierHitPct.toFixed(
              1
            )}% (${o.top2TierHitPct.toFixed(1)}% T1-2)</span>
        </div>`
          )
          .join("")
      : '';

    $("craft-vs-buy").textContent = plan.buyVsCraftVerdict;
  }

  function unmetRequirements(l1) {
    return l1?.buildBreakers?.some(w => w.code?.startsWith("req_")) ?? false;
  }

  function renderCompareBar() {
    const bar = $("compare-bar");
    if (!pinnedCompare || !currentVerdict || $("btn-pin-compare").disabled) {
      bar.classList.add("hidden");
      return;
    }
    bar.classList.remove("hidden");
    const a = pinnedCompare;
    const b = currentVerdict;
    const aScore = a.layer1Active?.compositePct ?? a.layer3Meta.score100 / 10;
    const bScore = b.layer1Active?.compositePct ?? b.layer3Meta.score100 / 10;
    if (a.rawItemText === b.rawItemText) {
      $("compare-grid").textContent = "Pinned · " + (a.item.name || a.item.baseName);
      return;
    }
    const comparable = a.layer1Active?.matchedSlot && a.layer1Active.matchedSlot === b.layer1Active?.matchedSlot
      && a.layer1Active.buildId === b.layer1Active.buildId && a.pobMetric === b.pobMetric
      && !unmetRequirements(a.layer1Active) && !unmetRequirements(b.layer1Active);
    const aWins = comparable && aScore > bScore;

    const col = (label, v, isWin) => `
      <div class="compare-col ${isWin ? "winner" : ""}">
        <div><strong>${label}: ${esc(v.item.name || v.item.baseName)}</strong> ${
      unmetRequirements(v.layer1Active) ? '<span class="pill pill-amber">Cannot equip</span>'
        : isWin ? '<span class="pill pill-green">Winner</span>' : ""
    }</div>
        <div>${v.pobMetric ? "PoB2 " : appState?.previewEnabled ? "Est. " : ""}Overall: <span class="${clsSign(v.layer1Active?.compositePct ?? 0)}">${fmtPct(
      v.layer1Active?.compositePct ?? 0
    )}</span> | DPS ${fmtPct(v.layer1Active?.dpsPct ?? 0)} | EHP ${fmtPct(
      v.layer1Active?.ehpPct ?? 0
    )}</div>
        <div class="item-meta">Meta ${v.layer3Meta.score100}/100${unmetRequirements(v.layer1Active) ? "" : " · " + esc(v.verdictLabel)}</div>
      </div>`;

    $("compare-grid").innerHTML = col("Pinned A", a, aWins) + col("Current B", b, comparable && bScore > aScore);
  }

  function itemCheckHint(settings) {
    if (settings.checkGameCopies) {
      return "Hover an item and press " + (settings.copyButton ? settings.copyButton + " or " : "") + "Ctrl+Alt+C";
    }
    const mouse = settings.mouseHotkey !== "none" && settings.mouseHotkey;
    const ocr = settings.ocrEnabled && (mouse || settings.checkHotkey);
    return ocr ? "Hover an item and press " + ocr : "Copy an item, then select Check clip";
  }

  function showCheckControls() {
    $("copy-controls").hidden = !$("set-game-copies").checked;
    $("ocr-controls").hidden = !$("set-ocr").checked;
  }

  function renderState(st) {
    const previous = appState?.profiles.find(p => p.id === appState.activeBuildId);
    const next = st.profiles.find(p => p.id === st.activeBuildId);
    const comparisonChanged = appState && (appState.activeBuildId !== st.activeBuildId ||
      previous?.updatedAt !== next?.updatedAt || previous?.pobCode !== next?.pobCode ||
      appState.settings.mode !== st.settings.mode || appState.settings.combatSimTier !== st.settings.combatSimTier);
    if (comparisonChanged) {
      pinnedCompare = null;
      renderCompareBar();
    }
    renderFilterSources(st);
    appState = st;
    if (st.previewEnabled) {
      // Unrelated state refreshes (campaign progress, pin, log watcher)
      // must not cancel an in-flight check or hide a verified badge.
      if (comparisonChanged) {
        generation++;
        $("pob-preview").hidden = true;
        $("btn-pin-compare").disabled = $("btn-equip-now").disabled = true;
      }
      const active = st.profiles.find(p => p.id === st.activeBuildId);
      if (active?.pobCode && active.pobCode !== preloaded) {
        preloaded = active.pobCode;
        invoke("preview_swap", {buildId: active.id, updatedAt: active.updatedAt, item: null})
          .catch(() => { if (preloaded === active.pobCode) preloaded = null; });
      }
    }
    $("hotkey-hint").textContent = itemCheckHint(st.settings);
    $("empty-card-sub").hidden = st.profiles.length > 0;
    $("btn-empty-import").hidden = st.profiles.length > 0;
    $("btn-pin").classList.toggle("active", Boolean(st.overlayPinned));
    $("btn-pin").setAttribute("aria-pressed", String(Boolean(st.overlayPinned)));
    $("btn-pin").textContent = st.overlayPinned ? "Pinned" : "Pin";

    $("btn-ninja-sync").hidden = !ninjaUrl(next?.sourceUrl);
    const sel = $("active-char-select");
    if (st.profiles.length) {
      sel.disabled = false;
      sel.innerHTML = st.profiles
        .map(
          (p) =>
            `<option value="${esc(p.id)}" ${p.id === st.activeBuildId ? "selected" : ""}>${esc(
              p.name
            )} (Lv ${p.level})</option>`
        )
        .join("");
    } else {
      sel.disabled = true;
      sel.innerHTML = `<option value="">No character imported</option>`;
    }

    renderWeakestSlots(st.weakestSlots);
    renderGameStatus(st.gameStatus);

    $("saved-chars-list").innerHTML = st.profiles.length
      ? st.profiles
          .map(
            (p) => `
          <div class="row-item">
            <div>
              <strong>${esc(p.name)}</strong>
              <div class="item-meta">${esc(p.ascendancy || p.className || "PoE2")} | Lv ${
              p.level
            } | ${p.equippedSlots.length} slots</div>
            </div>
            <div class="btn-row">
              ${
                p.id === st.activeBuildId
                  ? '<span class="pill pill-green">Active</span>'
                  : `<button class="btn btn-sm btn-ghost" data-act-char="${esc(p.id)}">Use</button>`
              }
              ${
                p.sourceUrl
                  ? `<button class="btn btn-sm btn-blue" data-ref-char="${esc(p.id)}" ${profileBusy ? "disabled" : ""} title="Re-sync from ${esc(p.source || "source")}">${ninjaUrl(p.sourceUrl) ? "Refresh &amp; Sync" : "Refresh"}</button>`
                  : ""
              }
              <button class="btn btn-sm btn-ghost" data-del-char="${esc(p.id)}">Remove</button>
            </div>
          </div>`
          )
          .join("")
      : '<div class="layer-sub">No saved characters yet.</div>';

    $("saved-guides-list").innerHTML = st.guides.length
      ? st.guides
          .map(
            (g) => `
          <div class="row-item">
            <div>
              <strong>${esc(g.name)}</strong>
              <div class="item-meta">${esc(g.ascendancy)} ${esc(g.mainSkill)} | ${
              g.gearSlots.length
            } slots</div>
            </div>
            <button class="btn btn-sm btn-ghost" data-del-guide="${esc(g.id)}">Remove</button>
          </div>`
          )
          .join("")
      : '<div class="layer-sub">No target guides saved.</div>';

    $("set-copy-button").value = st.settings.copyButton || "";
    $("set-ocr").checked = Boolean(st.settings.ocrEnabled);
    $("set-hotkey").value = st.settings.checkHotkey || "";
    $("set-mouse-hotkey").value = st.settings.mouseHotkey || "none";
    $("set-league").value = st.settings.league || "Conquerors of Wraeclast";
    $("set-mode").value = st.settings.mode || "balanced";
    $("set-tier").value = st.settings.combatSimTier || "auto";
    $("set-roll-buf").value = st.settings.priceCheckRollBufferPct ?? 0.85;
    $("set-game-copies").checked = Boolean(st.settings.checkGameCopies);
    $("set-poe2-only").checked = Boolean(st.settings.poe2FocusOnly);
    showCheckControls();
    $("set-auto-dismiss").checked = Boolean(st.settings.autoDismissOnMove);
    $("set-pob-watch").checked = Boolean(st.settings.pobAutoWatch);
    $("set-trade-sync").checked = Boolean(st.settings.tradeSyncEnabled);
    $("set-client-log").value = st.settings.clientLogPath || "";
    $("set-pob-dir").value = st.settings.pobBuildsDir || "";
    $("set-sync-port").value = st.settings.tradeSyncPort ?? 47821;
    $("set-sync-token").value = st.settings.tradeSyncToken || "";

    $("engine-meta").textContent =
      `Engine: ${st.templateCount.toLocaleString()} mod templates | ${st.craftPoolCategories} craft pools | ` +
      `${st.metaArchetypeCount} meta archetypes, ${st.metaUniqueCount} meta uniques | Economy cache: ${st.economyCount} items`;

    if (st.lastVerdict) {
      renderVerdict(st.lastVerdict);
    } else if (st.previewEnabled && currentVerdict) {
      currentVerdict = pinnedCompare = null;
      $("verdict-card").classList.add("hidden");
      $("empty-card").classList.remove("hidden");
    }
  }

  // Keep the disclosure nodes mounted across verdicts. A new item should
  // update the values without changing the player's preferred level of detail.
  function restoreSections() {
    for (const section of document.querySelectorAll("details[id]")) {
      const key = "overlay.open." + section.id;
      try {
        section.open = localStorage.getItem(key) === "1";
      } catch {
        // A locked WebView profile can still use the compact defaults.
      }
      section.addEventListener("toggle", () => {
        try {
          localStorage.setItem(key, section.open ? "1" : "0");
        } catch {
          // The current window still keeps the selection.
        }
      });
    }
  }

  function renderSim(s) {
    $("l1-sim").hidden = !s;
    if (!s) return;

    $("sim-tier").textContent = s.tierFullLabel + " · Sim";
    const rows = [];
    const changes = [];
    function metric(name, before, after, delta, unit, lowerIsBetter = false) {
      const tone = !delta ? "neu" : (delta < 0) === lowerIsBetter ? "pos" : "neg";
      const format = (n) => unit === "%" ? Number(n.toFixed(1)) + unit : n.toFixed(1) + unit;
      const diff = (delta > 0 ? "+" : "") + (unit === "%" ? Number(delta.toFixed(1)) + " pp" : format(delta));
      rows.push(`<tr><th>${name}</th><td>${format(before)}</td><td>${format(after)}</td><td class="${tone}">${diff}</td></tr>`);
      if (delta) changes.push(`<span>${name} <b class="${tone}">${diff}</b></span>`);
    }

    metric("Deathless", s.mapSurvivalPct - s.dMapSurvivalPct, s.mapSurvivalPct, s.dMapSurvivalPct, "%");
    metric("Maps/hr", s.baseMapsPerHour, s.mapsPerHour, s.dMapsPerHour, "");
    if (s.bossTtkValid) {
      metric("Boss time", s.baseBossTtkSec, s.bossTtkSec, s.dBossTtkSec, "s", true);
    }
    metric("Boss kills", s.baseBossKillPct, s.bossKillPct, s.bossKillPct - s.baseBossKillPct, "%");
    if (s.hasRealMana) {
      metric("Mana uptime", s.baseManaUptimePct, s.manaUptimePct, s.dManaUptimePct, "%");
    }
    $("sim-changes").innerHTML = changes.join("") || "No change";
    $("sim-rows").innerHTML = rows.join("");
    $("sim-info").textContent = `8 boss trials · 10 maps · ${s.elapsedMs.toFixed(2)} ms · pp = percentage points`;
  }

  let preloaded, generation = 0;
  async function showPreview(v, profile) {
    const seq = ++generation;
    const el = $("pob-preview");
    el.hidden = !appState?.previewEnabled || !profile || profile.id !== appState.activeBuildId
      || profile.hasStats === false || v.checkSource === "ocr" || v.item.itemClass === "Currency";
    if (el.hidden) return;
    const pin = $("btn-pin-compare"), equip = $("btn-equip-now");
    if (v.pobMetric) {
      el.title = "Score uses the active build in PoB2. Combat uses Rust trials. Craft, price and other builds are estimates.";
      el.textContent = "PoB2 · " + (v.pobMetric === "FullDPS" ? "Full" : "Main") + " DPS / EHP · " + v.layer1Active.matchedSlot;
      return;
    }
    const wasDisabled = equip.disabled;
    pin.disabled = equip.disabled = true;
    el.title = "Checking the active build";
    el.textContent = "PoB2 checking · estimates below";
    $("verdict-badge").textContent = "Est. " + $("verdict-badge").textContent;
    try {
      const r = await invoke("preview_swap", {
        buildId: profile.id, updatedAt: profile.updatedAt, item: v.rawItemText
      });
      if (seq !== generation || currentVerdict !== v) return;
      if (!r?.verdict?.pobMetric) throw Error("Incomplete comparison");
      renderVerdict(r.verdict);
    } catch (e) {
      if (seq !== generation || currentVerdict !== v) return;
      el.textContent = "Estimate · " + String(e).slice(0, 60);
      pin.disabled = false;
      equip.disabled = wasDisabled;
      renderCompareBar();
    }
  }

  function renderCraftPreview(v, active) {
    const preview = $("craft-preview");
    preview.hidden = true;
    preview.textContent = "";
    const cp = active?.craftPotential;
    if (!cp?.modeled || !active.matchedSlot || v.pobMetric || v.checkSource === "ocr" ||
        v.item.corrupted || v.item.mirrored || unmetRequirements(active) ||
        ![active.compositePct, cp.compositePct, cp.dpsPct, cp.ehpPct].every(Number.isFinite)) return;
    const changes = cp.itemChanges?.length ? " · " + esc(cp.itemChanges.join(" · ")) : "";
    const after = cp.compositePct;
    preview.innerHTML = `Est. after craft${changes}<br>Overall vs equipped ${fmtPct(active.compositePct)} → <strong class="${clsSign(after)}">${fmtPct(after)}</strong> · DPS ${fmtPct(cp.dpsPct)} · EHP ${fmtPct(cp.ehpPct)}`;
    preview.title = "Local estimate for quality and runes only. Random affix rolls are excluded.";
    preview.hidden = false;
  }

  function renderVerdict(v) {
    if (currentVerdict?.rawItemText !== v.rawItemText) $("view-card").scrollTop = 0;
    currentVerdict = v;
    $("empty-card").classList.add("hidden");
    $("verdict-card").classList.remove("hidden");
    $("latency-pill").textContent = $("latency-pill").title = "";
    $("item-name").title = `Local check · ${v.totalLocalMs.toFixed(2)} ms`;

    const banner = $("verdict-banner");
    banner.className = `verdict-banner v-${v.verdictCode}`;
    const labels = {
      EQUIP: "Upgrade", EQUIP_FIX: "Check stats", KEEP_ALT: "Keep for alt",
      KEEP_GUIDE: "Keep for guide", SELL: "Sell", VENDOR: "Low value",
    };
    const guideFit = v.verdictCode === "VENDOR" && v.layer2AltsGuides.guideMatches?.length;
    $("verdict-badge").textContent = guideFit ? "Review" : labels[v.verdictCode] || v.verdictLabel;
    $("verdict-badge").title = guideFit ? "Check guide matches" : v.verdictLabel + " · " + v.verdictReason;
    $("btn-equip-now").classList.toggle("btn-green", v.verdictCode === "EQUIP");
    $("btn-live-price").classList.toggle("btn-gold", v.verdictCode === "SELL");
    $("item-name").textContent =
      v.item.name && v.item.name !== v.item.baseName
        ? `${v.item.name} · ${v.item.baseName}`
        : v.item.baseName || v.item.name;
    const normalBase = v.item.rarity === "NORMAL" && v.item.itemClass !== "Currency";
    $("source-pill").hidden = normalBase && v.checkSource !== "ocr";
    $("source-pill").textContent =
      v.checkSource === "ocr"
        ? "OCR estimate"
        : normalBase ? ""
        : v.item.hasAdvancedModInfo
        ? "Advanced"
        : "Standard";
    const copyType = normalBase ? "No explicit modifiers" :
      v.item.hasAdvancedModInfo ? "Advanced modifier details" : "No advanced modifier details";
    $("source-pill").title = v.checkSource === "ocr" ? "Copy for exact stats"
      : v.checkSource === "hotkey" ? "In-game shortcut · " + copyType
      : v.checkSource === "clipboard" ? "Check clip · " + copyType : copyType;

    const metaParts = [v.item.rarity];
    if (v.item.itemLevel > 0) metaParts.push(`ilvl ${v.item.itemLevel}`);
    if (v.item.weaponDps > 0) metaParts.push(`${v.item.weaponDps.toFixed(0)} DPS`);
    if (v.item.energyShield > 0) metaParts.push(`${v.item.energyShield.toFixed(0)} ES`);
    if (v.item.armour > 0) metaParts.push(`${v.item.armour.toFixed(0)} AR`);
    if (v.item.evasion > 0) metaParts.push(`${v.item.evasion.toFixed(0)} EV`);
    if (v.item.hasAdvancedModInfo) {
      metaParts.push(`${v.item.prefixCount ?? 0}P / ${v.item.suffixCount ?? 0}S`);
      if (v.item.openPrefixes != null || v.item.openSuffixes != null) {
        metaParts.push(`Open: ${v.item.openPrefixes ?? 0}P, ${v.item.openSuffixes ?? 0}S`);
      }
    }
    if (v.item.corrupted) metaParts.push("Corrupted");
    $("item-meta").textContent = metaParts.join(" · ");
    $("verdict-reason").textContent = ["EQUIP", "EQUIP_FIX", "SELL", "VENDOR"].includes(v.verdictCode)
      ? "" : v.verdictReason;
    $("craft-hint-text").textContent = v.craftHint || "Check crafting options";

    // Layer 1
    const profile = appState?.profiles.find((p) => p.id === v.layer1Active?.buildId);
    const currency = v.item.itemClass === "Currency";
    const missingStats = profile?.hasStats === false;
    const l1 = currency || missingStats ? null : v.layer1Active;
    renderCraftPreview(v, l1);
    $("btn-pin-compare").disabled = currency || missingStats;
    $("btn-equip-now").hidden = currency;
    $("btn-pin-compare").hidden = currency;
    $("btn-open-craft-plan").parentElement.hidden = currency;
    $("layer3-box").hidden = currency;
    if (currency || missingStats) {
      $("verdict-badge").textContent = currency ? "Currency" : "Unscored";
      $("verdict-badge").title = "";
      $("verdict-reason").textContent = currency
        ? v.layer4Price.cachedLabel || "No cached price"
        : "Missing build stats · Reimport to score";
      $("btn-equip-now").classList.remove("btn-green");
    }
    if (l1) {
      $("layer1-box").classList.remove("hidden");
      $("l1-slot-pill").textContent = l1.matchedSlot
        ? `${l1.matchedSlot} · ${l1.oldItemName || l1.oldItemBase || "Equipped"}`
        : "No matching slot";
      $("l1-dps").textContent = fmtPct(l1.dpsPct);
      $("l1-dps").className = `metric-val ${clsSign(l1.dpsPct)}`;
      $("l1-ehp").textContent = fmtPct(l1.ehpPct);
      $("l1-ehp").className = `metric-val ${clsSign(l1.ehpPct)}`;
      $("l1-comp").textContent = fmtPct(l1.compositePct);
      $("l1-comp").className = `metric-val ${clsSign(l1.compositePct)}`;

      const d = l1.deltas;
      const chips = [];
      const addChip = (label, val, suf = "") => {
        if (Math.abs(val) >= 0.5) {
          chips.push(
            `<span class="chip ${clsSign(val)}">${val > 0 ? "+" : ""}${Math.round(val)}${suf} ${label}</span>`
          );
        }
      };
      addChip("Life", d.life);
      addChip("ES", d.es);
      addChip("AR", d.armour);
      addChip("EV", d.evasion);
      addChip("Spirit", d.spirit);
      addChip("Fire", d.fireRes, "%");
      addChip("Cold", d.coldRes, "%");
      addChip("Light", d.lightningRes, "%");
      addChip("Chaos", d.chaosRes, "%");
      addChip("MS", d.moveSpeed, "%");
      $("l1-deltas").innerHTML = chips.join("");

      const warnings = [...(l1.buildBreakers || []), ...(l1.combatSim?.warnings || [])];
      $("l1-breakers").innerHTML = warnings
        .map((w) => `<div class="warn-item ${esc(w.severity)}" title="${esc(w.detail)}">${esc(w.label)}</div>`)
        .join("");
      renderSim(l1.combatSim);

      const reasons = l1.exactReasons || [];
      $("l1-exact").hidden = !l1.needsExactPob || !reasons.length;
      $("exact-reasons").textContent = reasons.join(" · ");
      $("btn-equip-now").disabled = !l1.matchedSlot || unmetRequirements(l1);
      $("btn-equip-now").title = unmetRequirements(l1) ? "Item requirements not met" : "Update saved gear in the overlay";
    } else {
      $("layer1-box").classList.add("hidden");
      $("btn-equip-now").disabled = true;
    }

    showPreview(v, profile);
    // Affix tiers + roll bars
    $("mods-box").hidden = !v.item.modLines?.length;
    $("mods-box").querySelector("summary span").textContent = "Affixes (" + (v.item.modLines?.length || 0) + ")";
    $("mods-affix-pill").textContent = v.item.hasAdvancedModInfo ? "Exact Tiers" : "Standard Copy";
    $("mods-list").innerHTML = (v.item.modLines || [])
      .map((m) => {
        const slotChar = m.affixSlot === "prefix" ? "P" : m.affixSlot === "suffix" ? "S" : "";
        const tierLabel = m.tier != null ? `${slotChar}T${m.tier}` : m.source.toUpperCase();
        const tierCls = m.tier === 1 ? "t1" : m.tier === 2 ? "t2" : "";
        const rollHtml = (m.rollRanges || [])
          .map((rr) => {
            const pct = Math.max(0, Math.min(100, rr.rollPct));
            return `
              <div class="roll-bar-wrap">
                <span>${rr.value} (${rr.min}-${rr.max})</span>
                <div class="roll-track"><div class="roll-fill" style="width:${pct}%"></div></div>
                <span>${Math.round(rr.rollPct)}%</span>
              </div>`;
          })
          .join("");
        return `
          <div class="mod-row">
            <div class="mod-top">
              <span class="mod-text">${esc(m.line)}</span>
              <span class="tier-tag ${tierCls}" title="${esc(m.affixName)}">${esc(tierLabel)}</span>
            </div>
            ${rollHtml}
          </div>`;
      })
      .join("");

    // Layer 2
    const alts = v.layer2AltsGuides.bestAltUpgrades || [];
    const guides = v.layer2AltsGuides.guideMatches || [];
    $("layer2-box").hidden = currency || (!alts.length && !guides.length);
    $("l2-pill").textContent = [
      alts.length ? alts.length + (alts.length === 1 ? " alt " : " alts ") + fmtPct(alts[0].compositePct) : "",
      guides.length ? guides.length + (guides.length === 1 ? " guide" : " guides") : "",
    ].filter(Boolean).join(" · ");
    $("l2-content").innerHTML =
      alts.length + guides.length === 0
        ? "No upgrades for saved alts or target guides."
        : `<div class="meta-list">${[
            ...alts.map(
              (a) =>
                `<div class="row-item"><span><strong>Alt: ${esc(a.buildName)}</strong> (${esc(
                  a.matchedSlot
                )})</span><span class="pos">${fmtPct(a.compositePct)}</span></div>`
            ),
            ...guides.map(
              (g) =>
                `<div class="row-item"><span><strong>${esc(g.label)}</strong>: ${esc(
                  g.detail
                )}</span><span class="pill">Guide</span></div>`
            ),
          ].join("")}</div>`;

    // Layer 3
    const l3 = v.layer3Meta;
    $("l3-pill").textContent = `${l3.doNotVendor ? "Do not vendor · " : ""}${l3.score100}/100`;
    $("l3-pill").title = l3.tierLabel;
    $("l3-pill").className = `pill ${l3.doNotVendor ? "pill-amber" : "pill-muted"}`;
    $("l3-summary").textContent = l3.summary;
    $("l3-builds").innerHTML = (l3.topBuilds || [])
      .map(
        (b) => `
        <div class="row-item">
          <div><strong>${esc(b.buildName)}</strong><div class="item-meta">${b.matchedStats
          .map(esc)
          .join(", ")}</div></div>
          <span class="pill ${b.score100 >= 65 ? "pill-amber" : "pill-muted"}">${b.score100}/100</span>
        </div>`
      )
      .join("");

    renderLayer4(v.layer4Price);
    renderCompareBar();
  }

  function renderLayer4(p) {
    $("l4-pill").textContent = (p.liveMedianLabel && "Sample " + p.liveMedianLabel) || p.cachedLabel || (p.autoSelectedFilters?.length || 0) + " active";
    $("l4-live").hidden = !p.liveError && !["loading", "fetched"].includes(p.liveStatus);
    $("l4-cached").textContent = p.cachedLabel
      ? `Cached (${p.cachedSource || "economy"}): ${p.cachedLabel}`
      : p.trade2Summary;

    if (p.liveStatus === "loading") {
      $("l4-live").innerHTML = `<span class="pill">Checking listings…</span>`;
    } else if (p.liveStatus === "fetched") {
      $("l4-live").innerHTML =
        `<strong>Trade</strong> ${p.liveListingCount ?? 0} listings | Min: <strong>${esc(
          p.liveMinLabel
        )}</strong> | Sample median: <strong>${esc(p.liveMedianLabel)}</strong>` +
        (p.liveSamplePrices?.length
          ? `<div class="item-meta">Samples: ${p.liveSamplePrices.map(esc).join(", ")}</div>`
          : "");
    } else if (p.liveError) {
      $("l4-live").innerHTML = `<div class="warn-item medium">${esc(p.liveError)}</div>`;
    } else {
      $("l4-live").innerHTML = `<span class="item-meta">Click "Price" to query Trade2 on demand, or "Trade2" to open in Chrome.</span>`;
    }

    $("l4-filters").innerHTML = (p.autoSelectedFilters || [])
      .map((f) => `<span class="chip">${esc(f.label)} &ge; ${f.minValue}</span>`)
      .join("");
  }

  async function evaluateText(rawText) {
    if (!invoke) return;
    try {
      const verdict = await invoke("check_item_text", {
        rawText,
        runCombatSim: true,
        checkSource: rawText === currentVerdict?.rawItemText ? currentVerdict.checkSource : "manual",
      });
      renderVerdict(verdict);
      setPrimaryView("card");
    } catch (err) {
      $("latency-pill").textContent = $("latency-pill").title = String(err);
    }
  }

  async function openCraftForText(rawText) {
    if (!invoke || !rawText) return;
    const plan = await invoke("get_craft_plan_for_item", { rawText });
    renderCraftPlan(plan);
    setHubTab("craft");
  }

  async function bindUpdates() {
    const badge = $("update-ready");
    const check = $("btn-update");
    const automatic = $("auto-update");
    const message = $("update-status");
    let current;
    function show(status) {
      current = status;
      const restarting = status.phase === "restarting";
      const progress = { checking: "Checking…", downloading: "Downloading…", restarting: "Restarting…" }[status.phase];
      badge.hidden = !status.readyVersion;
      badge.title = status.readyVersion
        ? `v${status.readyVersion} verified. Open update settings.`
        : "";
      $("update-version").textContent = "v" + status.version;
      check.textContent = progress || (status.readyVersion ? "Restart to update"
        : status.phase === "retry" ? "Retry update" : "Check for updates");
      check.classList.toggle("restart-ready", Boolean(status.readyVersion && !progress));
      check.disabled = Boolean(progress) || !status.available;
      automatic.disabled = restarting || !status.available;
      automatic.checked = status.automatic;
      message.textContent = status.message;
    }
    if (listen) await listen("update-status", event => show(event.payload));
    show(await invoke("update_status"));
    badge.addEventListener("click", () => {
      setHubTab("chars");
      message.scrollIntoView({ block: "center" });
    });
    automatic.addEventListener("change", async () => {
      automatic.disabled = true;
      try {
        show(await invoke("automatic_updates", { enabled: automatic.checked }));
      } catch (error) {
        automatic.checked = !automatic.checked;
        automatic.disabled = false;
        message.textContent = String(error);
      }
    });
    check.addEventListener("click", async () => {
      if (check.disabled) return;
      check.disabled = true;
      try {
        if (current.readyVersion) {
          automatic.disabled = true;
          check.textContent = "Restarting…";
          show(await invoke("restart_for_update", { version: current.readyVersion }));
        } else {
          await invoke("check_for_update");
        }
      } catch (error) {
        show(current);
        message.textContent = String(error);
      }
    });
  }

  async function init() {
    restoreSections();
    for (const name of ["card", "campaign", "hub"]) {
      $(`btn-mode-${name}`).addEventListener("click", () => setPrimaryView(name));
    }
    fetch("campaign.json")
      .then(response => response.json())
      .then(data => {
        campaign = window.createCampaign(data, $, esc);
        updateCampaign();
      })
      .catch(() => {
        $("campaign-status").textContent = "Could not load the bundled campaign checklist.";
      });
    $("set-game-copies").addEventListener("change", showCheckControls);
    $("set-ocr").addEventListener("change", showCheckControls);
    if (!invoke) {
      $("latency-pill").textContent = "Preview";
      return;
    }

    // Bind window drag, close, hide, and tab controls FIRST so UI controls always work
    const topbar = document.querySelector(".topbar");
    topbar?.addEventListener("mousedown", (e) => {
      if (e.button !== 0) return;
      if (e.target instanceof Element && e.target.closest("button, select, input, a")) return;
      e.preventDefault();
      invoke("start_window_drag").catch(() => {});
    });

    $("hub-tab-weakest").addEventListener("click", () => setHubTab("weakest"));
    $("hub-tab-craft").addEventListener("click", () => setHubTab("craft"));
    $("hub-tab-filter").addEventListener("click", () => setHubTab("filter"));
    $("hub-panel-filter").addEventListener("change", previewFilter);
    $("btn-save-filter").addEventListener("click", saveFilter);
    $("hub-tab-chars").addEventListener("click", () => setHubTab("chars"));
    $("btn-goto-import")?.addEventListener("click", () => setHubTab("chars"));
    $("btn-empty-import")?.addEventListener("click", () => setHubTab("chars"));
    $("btn-empty-clip")?.addEventListener("click", async () => {
      try {
        renderVerdict(await invoke("check_clipboard_now"));
        setPrimaryView("card");
      } catch (err) {
        $("latency-pill").textContent = $("latency-pill").title = String(err);
      }
    });

    $("btn-pin").addEventListener("click", async () => {
      const next = !Boolean(appState?.overlayPinned);
      const val = await invoke("set_overlay_pinned", { pinned: next });
      if (appState) appState.overlayPinned = val;
      $("btn-pin").classList.toggle("active", val);
      $("btn-pin").setAttribute("aria-pressed", String(val));
      $("btn-pin").textContent = val ? "Pinned" : "Pin";
    });
    $("btn-dismiss")?.addEventListener("click", () => invoke("dismiss_overlay_card").catch(() => {}));
    $("btn-quit")?.addEventListener("click", () => invoke("quit_app").catch(() => {}));
    window.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && !$("campaign-review").open) invoke("dismiss_overlay_card").catch(() => {});
    });

    let rendered = false;
    try {
      renderState(await invoke("get_overlay_state"));
      rendered = true;
    } catch (err) {
      $("latency-pill").textContent = `Init err: ${err}`;
    }

    if (listen) {
      try {
        await listen("ninja-attention", () => {
          if (profileBusy) syncStatus("Check the poe.ninja window to sign in or choose Copy PoB.");
        });
        await listen("copy-button-error", (ev) => {
          $("latency-pill").textContent = $("latency-pill").title = ev.payload;
          $("settings-status").textContent = ev.payload;
        });
        await listen("overlay-verdict", (ev) => {
          if (ev.payload) {
            renderVerdict(ev.payload);
            setPrimaryView("card");
          }
        });
        await listen("open-hub", () => setHubTab("weakest"));
        await listen("state-refreshed", (ev) => {
          if (ev.payload) renderState(ev.payload);
        });
        await listen("game-status-updated", (ev) => {
          if (ev.payload) renderGameStatus(ev.payload);
        });
        await listen("campaign-progress", ({ payload: [buildId, rewards] }) => {
          if (appState?.activeBuildId !== buildId) return;
          appState.loggedRewards = rewards;
          updateCampaign();
        });
        await listen("check-text-request", (ev) => {
          if (ev.payload) evaluateText(String(ev.payload));
        });
      } catch (err) {
        console.warn("Event listener registration failed:", err);
      }
    }

    $("active-char-select").addEventListener("change", async (e) => {
      renderState(await invoke("set_active_character", { id: e.target.value }));
      if (currentVerdict?.rawItemText) await evaluateText(currentVerdict.rawItemText);
    });

    $("btn-check-clip").addEventListener("click", async () => {
      try {
        renderVerdict(await invoke("check_clipboard_now"));
        setPrimaryView("card");
      } catch (err) {
        $("latency-pill").textContent = $("latency-pill").title = String(err);
      }
    });

    // Manual paste check bench
    $("btn-bench-eval")?.addEventListener("click", () => evaluateText($("bench-input").value));
    $("btn-bench-craft")?.addEventListener("click", () => openCraftForText($("bench-input").value));

    // Card Hero actions
    $("btn-open-craft-plan").addEventListener("click", () => {
      if (currentVerdict?.rawItemText) openCraftForText(currentVerdict.rawItemText);
    });
    $("btn-pin-compare").addEventListener("click", () => {
      if (!currentVerdict) return;
      pinnedCompare = currentVerdict;
      renderCompareBar();
    });
    $("btn-clear-compare").addEventListener("click", () => {
      pinnedCompare = null;
      renderCompareBar();
    });
    $("btn-equip-now").addEventListener("click", async () => {
      try {
        const next = await invoke("equip_last_item", { slotOverride: null });
        pinnedCompare = null;
        renderState(next);
        if (currentVerdict?.rawItemText) await evaluateText(currentVerdict.rawItemText);
      } catch (err) {
        $("verdict-reason").textContent = `Equip failed: ${err}`;
      }
    });
    $("btn-live-price").addEventListener("click", async () => {
      if (!currentVerdict?.rawItemText) return;
      renderLayer4({ ...currentVerdict.layer4Price, liveStatus: "loading" });
      const checked = currentVerdict;
      try {
        const price = await invoke("run_live_price_check", { rawText: checked.rawItemText });
        if (checked !== currentVerdict) return;
        checked.layer4Price = price;
        renderLayer4(price);
      } catch (error) {
        if (checked === currentVerdict) renderLayer4({ ...checked.layer4Price, liveStatus: "error", liveError: String(error) });
      }
    });
    $("btn-open-trade2").addEventListener("click", () => {
      if (currentVerdict?.layer4Price?.trade2Url) {
        invoke("open_trade2_url", { url: currentVerdict.layer4Price.trade2Url });
      }
    });
    $("btn-craft-buy-compare").addEventListener("click", () => {
      if (currentCraftPlan?.compareBuyUrl) {
        invoke("open_trade2_url", { url: currentCraftPlan.compareBuyUrl });
      }
    });

    // Character & Guide import
    function syncStatus(message, done = false) {
      $("import-status").textContent = message;
      if (ribbonSync) {
        const bar = $("ninja-status");
        bar.hidden = false;
        bar.textContent = message;
        if (done) statusTimer = setTimeout(() => { bar.hidden = true; }, 8000);
      }
    }

    function updateImportButton() {
      $("btn-import-active").textContent = ninjaUrl($("import-input").value) ? "Import & Sync" : "Import Character";
    }
    $("import-input").addEventListener("input", updateImportButton);

    function setBusy(busy, ribbon = false) {
      profileBusy = busy;
      ribbonSync = ribbon;
      if (busy) {
        clearTimeout(statusTimer);
        $("ninja-status").hidden = true;
      }
      for (const id of ["btn-import-active", "btn-import-guide", "btn-ninja-sync"]) $(id).disabled = busy;
      $("btn-ninja-sync").textContent = busy && ribbon ? "…" : "↻";
      for (const btn of document.querySelectorAll("[data-ref-char]")) btn.disabled = busy;
    }

    async function refreshCharacter(id, ribbon = false) {
      const profile = appState?.profiles.find(p => p.id === id);
      if (!profile || profileBusy) return;
      setBusy(true, ribbon);
      syncStatus(ninjaUrl(profile.sourceUrl) ? "Refreshing on poe.ninja…" : "Refreshing character…");
      try {
        const next = await invoke("refresh_character", { id });
        renderState(next);
        const updated = next.profiles.find(p => p.id === id);
        const detail = updated ? `${updated.name} · Lv ${updated.level} · ${updated.equippedSlots.length} slots` : "";
        syncStatus([next.syncNote || "Character refreshed.", detail].filter(Boolean).join(" "), true);
      } catch (err) {
        syncStatus(`Refresh failed: ${err}`, true);
      } finally {
        setBusy(false);
      }
    }
    $("btn-ninja-sync").addEventListener("click", () => refreshCharacter(appState?.activeBuildId, true));

    async function doImport(asGuide) {
      if (profileBusy) return;
      setBusy(true);
      const raw = $("import-input").value.trim();
      syncStatus(ninjaUrl(raw) ? "Refreshing on poe.ninja…" : "Importing…");
      try {
        const next = await invoke("import_character", {
          input: raw,
          name: $("import-name").value || null,
          asGuide,
          makeActive: !asGuide,
        });
        renderState(next);
        if ($("import-input").value.trim() === raw) {
          $("import-input").value = "";
          $("import-name").value = "";
          updateImportButton();
        }
        const imported = next.profiles?.[0];
        const message = asGuide
          ? "Target Guide imported."
          : imported
          ? `Imported ${imported.name} (Lv ${imported.level}, ${imported.equippedSlots.length} slots).`
          : "Character imported.";
        syncStatus(next.syncNote ? next.syncNote + " " + message : message);
      } catch (err) {
        syncStatus(`Import failed: ${err}`);
      } finally {
        setBusy(false);
      }
    }
    $("btn-import-active").addEventListener("click", () => doImport(false));
    $("btn-import-guide").addEventListener("click", () => doImport(true));

    $("btn-scan-pob").addEventListener("click", async () => {
      const files = await invoke("scan_pob2_builds");
      $("pob-files-list").innerHTML = files.length
        ? files
            .slice(0, 12)
            .map(
              (f) => `
            <div class="row-item">
              <span title="${esc(f.path)}">${esc(f.name)}</span>
              <div class="btn-row">
                <button class="btn btn-sm btn-gold" data-imp-file="${esc(f.path)}" data-guide="0">Import</button>
                <button class="btn btn-sm btn-ghost" data-imp-file="${esc(f.path)}" data-guide="1">Guide</button>
              </div>
            </div>`
            )
            .join("")
        : '<div class="layer-sub">No .xml files found in Documents or OneDrive\\Documents\\Path of Building (PoE2)\\Builds.</div>';
    });

    // Delegated clicks for Weakest Slots, Characters, Guides, and PoB files
    document.body.addEventListener("click", async (e) => {
      const t = e.target;
      if (!(t instanceof HTMLElement)) return;
      if (t.dataset.buyUrl) {
        invoke("open_trade2_url", { url: t.dataset.buyUrl });
      } else if (t.dataset.craftSlot && t.dataset.craftCat) {
        const plan = await invoke("get_craft_plan_for_slot", {
          slot: t.dataset.craftSlot,
          category: t.dataset.craftCat,
        });
        renderCraftPlan(plan);
        setHubTab("craft");
      } else if (t.dataset.craftRaw) {
        const slotEntry = appState?.weakestSlots?.find((s) => s.slot === t.dataset.craftRaw);
        if (slotEntry?.rawItem) await openCraftForText(slotEntry.rawItem);
      } else if (t.dataset.actChar) {
        renderState(await invoke("set_active_character", { id: t.dataset.actChar }));
        if (currentVerdict?.rawItemText) await evaluateText(currentVerdict.rawItemText);
      } else if (t.dataset.refChar) {
        await refreshCharacter(t.dataset.refChar);
      } else if (t.dataset.delChar) {
        renderState(await invoke("delete_character", { id: t.dataset.delChar }));
      } else if (t.dataset.delGuide) {
        renderState(await invoke("delete_guide", { id: t.dataset.delGuide }));
      } else if (t.dataset.impFile) {
        $("import-status").textContent = "Importing XML...";
        try {
          const next = await invoke("import_pob2_xml_file", {
            path: t.dataset.impFile,
            asGuide: t.dataset.guide === "1",
          });
          renderState(next);
          $("import-status").textContent = "Imported PoB2 XML file.";
        } catch (err) {
          $("import-status").textContent = `XML import failed: ${err}`;
        }
      }
    });

    // Save settings & Economy refresh
    $("btn-save-settings").addEventListener("click", async () => {
      const nextSettings = {
        ...appState.settings,
        copyButton: $("set-copy-button").value,
        ocrEnabled: $("set-ocr").checked,
        checkHotkey: $("set-hotkey").value.trim(),
        mouseHotkey: $("set-mouse-hotkey").value,
        league: $("set-league").value.trim() || "Conquerors of Wraeclast",
        mode: $("set-mode").value,
        combatSimTier: $("set-tier").value,
        priceCheckRollBufferPct: Number($("set-roll-buf").value || 0.85),
        checkGameCopies: $("set-game-copies").checked,
        poe2FocusOnly: $("set-poe2-only").checked,
        autoDismissOnMove: $("set-auto-dismiss").checked,
        pobAutoWatch: $("set-pob-watch").checked,
        tradeSyncEnabled: $("set-trade-sync").checked,
        clientLogPath: $("set-client-log").value.trim(),
        pobBuildsDir: $("set-pob-dir").value.trim(),
        tradeSyncPort: Number($("set-sync-port").value || 47821),
      };
      try {
        renderState(await invoke("update_settings", { settings: nextSettings }));
        $("settings-status").textContent = "Settings saved.";
      } catch (err) {
        $("settings-status").textContent = String(err);
      }
      $("settings-status").scrollIntoView({ block: "nearest" });
    });

    $("btn-refresh-econ").addEventListener("click", async () => {
      $("settings-status").textContent = "Refreshing poe2scout / poe.ninja prices (Uniques, Runes, Gems, Essences, Omens)...";
      try {
        const count = await invoke("refresh_economy");
        renderState(await invoke("get_overlay_state"));
        $("settings-status").textContent = `Cached ${count} economy prices.`;
      } catch (err) {
        $("settings-status").textContent = `Economy refresh failed: ${err}`;
      }
    });
    if (rendered) {
      bindUpdates().catch(() => { $("update-status").textContent = "Updates unavailable."; });
    }
  }

  init();
})();
