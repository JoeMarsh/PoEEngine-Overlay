(() => {
  const invoke = window.__TAURI__?.core?.invoke;
  const listen = window.__TAURI__?.event?.listen;

  let appState = null;
  let currentVerdict = null;
  let pinnedCompare = null;
  let currentCraftPlan = null;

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
    const isHub = mode === "hub";
    $("btn-mode-card").classList.toggle("active", !isHub);
    $("btn-mode-hub").classList.toggle("active", isHub);
    $("view-card").classList.toggle("active", !isHub);
    $("view-hub").classList.toggle("active", isHub);
    if (invoke && isHub) {
      invoke("set_hub_mode", { inHub: true }).catch(() => {});
    }
  }

  function setHubTab(tab) {
    setPrimaryView("hub");
    for (const name of ["weakest", "craft", "chars"]) {
      $(`hub-tab-${name}`).classList.toggle("active", name === tab);
      $(`hub-panel-${name}`).classList.toggle("active", name === tab);
    }
  }

  function renderGameStatus(gs) {
    if (!gs) return;
    const pill = $("zone-pill");
    if (gs.currentArea) {
      pill.classList.remove("hidden");
      pill.textContent = `${gs.currentArea} (${gs.autoSimTier})`;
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
          <button class="btn btn-sm btn-gold" data-buy-url="${esc(s.buyUrl)}" title="${esc(s.buySummary)}">Buy</button>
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
      $("craft-guaranteed").innerHTML = `<strong>Guaranteed Gain:</strong> ${esc(plan.guaranteedGainSummary)}`;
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
      : '<div class="layer-sub">No open affix slots to slam.</div>';

    $("craft-vs-buy").textContent = plan.buyVsCraftVerdict;
  }

  function renderCompareBar() {
    const bar = $("compare-bar");
    if (!pinnedCompare || !currentVerdict) {
      bar.classList.add("hidden");
      return;
    }
    bar.classList.remove("hidden");
    const a = pinnedCompare;
    const b = currentVerdict;
    const aScore = a.layer1Active?.compositePct ?? a.layer3Meta.score100 / 10;
    const bScore = b.layer1Active?.compositePct ?? b.layer3Meta.score100 / 10;
    const aWins = aScore >= bScore;

    const col = (label, v, isWin) => `
      <div class="compare-col ${isWin ? "winner" : ""}">
        <div><strong>${label}: ${esc(v.item.name || v.item.baseName)}</strong> ${
      isWin ? '<span class="pill pill-green">Winner</span>' : ""
    }</div>
        <div>Overall: <span class="${clsSign(v.layer1Active?.compositePct ?? 0)}">${fmtPct(
      v.layer1Active?.compositePct ?? 0
    )}</span> | DPS ${fmtPct(v.layer1Active?.dpsPct ?? 0)} | EHP ${fmtPct(
      v.layer1Active?.ehpPct ?? 0
    )}</div>
        <div class="item-meta">Meta ${v.layer3Meta.score100}/100 | ${esc(v.verdictLabel)}</div>
      </div>`;

    $("compare-grid").innerHTML = col("Pinned A", a, aWins) + col("Current B", b, !aWins);
  }

  function renderState(st) {
    appState = st;
    $("hotkey-hint").textContent = st.settings.checkHotkey || "Alt+E";
    $("btn-pin").classList.toggle("active", Boolean(st.overlayPinned));
    $("btn-pin").textContent = st.overlayPinned ? "Pinned" : "Pin";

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
      sel.innerHTML = `<option value="">No character imported yet (Meta &amp; Price Check active)</option>`;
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
                  ? `<button class="btn btn-sm btn-blue" data-ref-char="${esc(p.id)}" title="Re-sync from ${esc(p.source || "source")}">Refresh</button>`
                  : ""
              }
              <button class="btn btn-sm btn-ghost" data-del-char="${esc(p.id)}">Del</button>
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
            <button class="btn btn-sm btn-ghost" data-del-guide="${esc(g.id)}">Del</button>
          </div>`
          )
          .join("")
      : '<div class="layer-sub">No target guides saved.</div>';

    $("set-hotkey").value = st.settings.checkHotkey || "Alt+E";
    $("set-mouse-hotkey").value = st.settings.mouseHotkey || "none";
    $("set-league").value = st.settings.league || "Conquerors of Wraeclast";
    $("set-mode").value = st.settings.mode || "balanced";
    $("set-tier").value = st.settings.combatSimTier || "auto";
    $("set-roll-buf").value = st.settings.priceCheckRollBufferPct ?? 0.85;
    $("set-hover-ocr").checked = Boolean(st.settings.hoverOcrEnabled);
    $("set-poe2-only").checked = Boolean(st.settings.poe2FocusOnly);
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
    }
  }

  function renderVerdict(v) {
    currentVerdict = v;
    $("empty-card").classList.add("hidden");
    $("verdict-card").classList.remove("hidden");
    $("latency-pill").textContent = `${v.totalLocalMs.toFixed(2)} ms`;

    const banner = $("verdict-banner");
    banner.className = `verdict-banner v-${v.verdictCode}`;
    $("verdict-badge").textContent = v.verdictLabel;
    $("item-name").textContent =
      v.item.name && v.item.name !== v.item.baseName
        ? `${v.item.name} (${v.item.baseName})`
        : v.item.baseName || v.item.name;
    $("source-pill").textContent =
      v.checkSource === "ocr"
        ? "Hover OCR (Alt+E for exact)"
        : v.item.hasAdvancedModInfo
        ? "Ctrl+Alt+C Exact"
        : "Ctrl+C";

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
    $("item-meta").textContent = metaParts.join(" | ");
    $("verdict-reason").textContent = v.verdictReason;
    $("craft-hint-text").textContent = v.craftHint || "Inspect crafting path and mod-pool hit odds.";

    // Layer 1
    const l1 = v.layer1Active;
    if (l1) {
      $("layer1-box").classList.remove("hidden");
      $("l1-slot-pill").textContent = l1.matchedSlot
        ? `${l1.matchedSlot} vs ${l1.oldItemName || l1.oldItemBase || "Equipped"}`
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

      $("l1-breakers").innerHTML = (l1.buildBreakers || [])
        .map(
          (w) =>
            `<div class="warn-item ${esc(w.severity)}"><strong>${esc(w.label)}</strong>: ${esc(
              w.detail
            )}</div>`
        )
        .join("");

      if (l1.combatSim) {
        const s = l1.combatSim;
        $("l1-sim").classList.remove("hidden");
        const parts = [
          `<strong>${esc(s.tierLabel)} Sim</strong> (${s.elapsedMs.toFixed(2)} ms):`,
          `Surv ${s.mapSurvivalPct.toFixed(0)}% (${fmtPct(s.dMapSurvivalPct)})`,
          `Maps/hr ${s.mapsPerHour.toFixed(1)} (${s.dMapsPerHour >= 0 ? "+" : ""}${s.dMapsPerHour.toFixed(1)})`,
        ];
        if (s.bossTtkValid) {
          parts.push(`Boss TTK ${s.bossTtkSec.toFixed(1)}s (${s.dBossTtkSec >= 0 ? "+" : ""}${s.dBossTtkSec.toFixed(1)}s)`);
        }
        if (s.hasRealMana) parts.push(`Mana ${s.manaUptimePct.toFixed(0)}%`);
        $("l1-sim").innerHTML = parts.join(" | ");
      } else {
        $("l1-sim").classList.add("hidden");
      }

      if (l1.needsExactPob && l1.exactReasons?.length) {
        $("l1-exact").classList.remove("hidden");
        $("l1-exact").textContent = `Exact PoB2 note: ${l1.exactReasons.join("; ")}`;
      } else {
        $("l1-exact").classList.add("hidden");
      }
      $("btn-equip-now").disabled = !l1.matchedSlot;
    } else {
      $("layer1-box").classList.add("hidden");
      $("btn-equip-now").disabled = true;
    }

    // Affix tiers + roll bars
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
    $("l2-pill").textContent =
      alts.length + guides.length > 0 ? `${alts.length} Alts / ${guides.length} Guides` : "No match";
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
    $("l3-pill").textContent = `${l3.score100}/100 (${l3.tierLabel})`;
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
    $("l4-pill").textContent = p.cachedLabel || (p.liveMedianLabel ? `Live: ${p.liveMedianLabel}` : "Ready");
    $("l4-cached").textContent = p.cachedLabel
      ? `Cached (${p.cachedSource || "economy"}): ${p.cachedLabel}`
      : p.trade2Summary;

    if (p.liveStatus === "loading") {
      $("l4-live").innerHTML = `<span class="pill">Querying pathofexile.com/api/trade2...</span>`;
    } else if (p.liveStatus === "fetched") {
      $("l4-live").innerHTML =
        `<strong>Live Trade2:</strong> ${p.liveListingCount ?? 0} listings | Min: <strong>${esc(
          p.liveMinLabel
        )}</strong> | Median: <strong>${esc(p.liveMedianLabel)}</strong>` +
        (p.liveSamplePrices?.length
          ? `<div class="item-meta">Samples: ${p.liveSamplePrices.map(esc).join(", ")}</div>`
          : "");
    } else if (p.liveError) {
      $("l4-live").innerHTML = `<div class="warn-item medium">${esc(p.liveError)}</div>`;
    } else {
      $("l4-live").innerHTML = `<span class="item-meta">Click "Live Price" to query Trade2 on demand, or "Trade2" to open in Chrome.</span>`;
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
        checkSource: "manual",
      });
      renderVerdict(verdict);
      setPrimaryView("card");
    } catch (err) {
      $("latency-pill").textContent = String(err);
    }
  }

  async function openCraftForText(rawText) {
    if (!invoke || !rawText) return;
    const plan = await invoke("get_craft_plan_for_item", { rawText });
    renderCraftPlan(plan);
    setHubTab("craft");
  }

  async function init() {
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

    $("btn-mode-card").addEventListener("click", () => setPrimaryView("card"));
    $("btn-mode-hub").addEventListener("click", () => setPrimaryView("hub"));
    $("hub-tab-weakest").addEventListener("click", () => setHubTab("weakest"));
    $("hub-tab-craft").addEventListener("click", () => setHubTab("craft"));
    $("hub-tab-chars").addEventListener("click", () => setHubTab("chars"));
    $("btn-goto-import")?.addEventListener("click", () => setHubTab("chars"));
    $("btn-empty-import")?.addEventListener("click", () => setHubTab("chars"));
    $("btn-empty-clip")?.addEventListener("click", async () => {
      try {
        renderVerdict(await invoke("check_clipboard_now"));
        setPrimaryView("card");
      } catch (err) {
        $("latency-pill").textContent = String(err);
      }
    });

    $("btn-pin").addEventListener("click", async () => {
      const next = !Boolean(appState?.overlayPinned);
      const val = await invoke("set_overlay_pinned", { pinned: next });
      if (appState) appState.overlayPinned = val;
      $("btn-pin").classList.toggle("active", val);
      $("btn-pin").textContent = val ? "Pinned" : "Pin";
    });
    $("btn-dismiss")?.addEventListener("click", () => invoke("dismiss_overlay_card").catch(() => {}));
    $("btn-quit")?.addEventListener("click", () => invoke("quit_app").catch(() => {}));
    window.addEventListener("keydown", (e) => {
      if (e.key === "Escape") invoke("dismiss_overlay_card").catch(() => {});
    });

    try {
      renderState(await invoke("get_overlay_state"));
    } catch (err) {
      $("latency-pill").textContent = `Init err: ${err}`;
    }

    if (listen) {
      try {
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
        $("latency-pill").textContent = String(err);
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
        renderState(await invoke("equip_last_item", { slotOverride: null }));
        if (currentVerdict?.rawItemText) await evaluateText(currentVerdict.rawItemText);
      } catch (err) {
        $("verdict-reason").textContent = `Equip failed: ${err}`;
      }
    });
    $("btn-live-price").addEventListener("click", async () => {
      if (!currentVerdict?.rawItemText) return;
      renderLayer4({ ...currentVerdict.layer4Price, liveStatus: "loading" });
      const res = await invoke("run_live_price_check", { rawText: currentVerdict.rawItemText });
      currentVerdict.layer4Price = res;
      renderLayer4(res);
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
    async function doImport(asGuide) {
      const raw = $("import-input").value.trim();
      const isNinja = /poe\.ninja\/.+\/character\//i.test(raw);
      $("import-status").textContent = isNinja
        ? "Opening poe.ninja window to load your character (sign in if asked; closes automatically)..."
        : "Importing...";
      try {
        const next = await invoke("import_character", {
          input: raw,
          name: $("import-name").value || null,
          asGuide,
          makeActive: !asGuide,
        });
        renderState(next);
        $("import-input").value = "";
        $("import-name").value = "";
        const imported = next.profiles?.[0];
        $("import-status").textContent = asGuide
          ? "Target Guide imported."
          : imported
          ? `Imported ${imported.name} (Lv ${imported.level}, ${imported.equippedSlots.length} slots).`
          : "Character imported.";
      } catch (err) {
        $("import-status").textContent = `Import failed: ${err}`;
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
      } else if (t.dataset.refChar) {
        $("import-status").textContent = "Refreshing character (opening poe.ninja if needed)...";
        try {
          const next = await invoke("refresh_character", { id: t.dataset.refChar });
          renderState(next);
          const refreshed = next.profiles?.find((p) => p.id === t.dataset.refChar);
          $("import-status").textContent = refreshed
            ? `Refreshed ${refreshed.name} (Lv ${refreshed.level}, ${refreshed.equippedSlots.length} slots).`
            : "Character refreshed.";
        } catch (err) {
          $("import-status").textContent = `Refresh failed: ${err}`;
        }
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
        checkHotkey: $("set-hotkey").value.trim() || "Alt+E",
        mouseHotkey: $("set-mouse-hotkey").value,
        league: $("set-league").value.trim() || "Conquerors of Wraeclast",
        mode: $("set-mode").value,
        combatSimTier: $("set-tier").value,
        priceCheckRollBufferPct: Number($("set-roll-buf").value || 0.85),
        hoverOcrEnabled: $("set-hover-ocr").checked,
        poe2FocusOnly: $("set-poe2-only").checked,
        autoDismissOnMove: $("set-auto-dismiss").checked,
        pobAutoWatch: $("set-pob-watch").checked,
        tradeSyncEnabled: $("set-trade-sync").checked,
        clientLogPath: $("set-client-log").value.trim(),
        pobBuildsDir: $("set-pob-dir").value.trim(),
        tradeSyncPort: Number($("set-sync-port").value || 47821),
      };
      renderState(await invoke("update_settings", { settings: nextSettings }));
      $("settings-status").textContent = "Settings saved.";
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
  }

  init();
})();
