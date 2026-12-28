// Primary zone IDs encode the act (G1_2, G2_town, ...). Related stops
// such as the Deserted Post inherit the act of their objective.
window.createCampaign = function ({ zones, objectives: catalog }, $, esc) {
  const normalize = name => name.trim().toLowerCase().replace(/^the /, "").replaceAll("’", "'");
  const zoneByName = new Map(Object.entries(zones).map(([id, name]) =>
    [normalize(name), { act: Number(id[1]), name }]));
  for (const task of catalog) {
    for (const id of task.zones) {
      zoneByName.get(normalize(zones[id])).act = Number(task.zones[0][1]);
    }
  }

  const acts = new Map();
  let objectives;
  let league;
  const list = $("campaign-list");
  const follow = $("campaign-follow");
  const hide = $("campaign-hide");
  const review = $("campaign-review");
  const options = $("campaign-options");
  const selectAll = $("campaign-all");
  const apply = $("campaign-apply");
  let selected = 1;
  let current = null;
  let status = {};
  let storageKey;
  let imported = new Set();
  let logged = new Set();
  let checkedHere = new Set();
  let uncheckedHere = new Set();
  let saved = true;

  const automatic = id => logged.has(id) || imported.has(id);
  const canReset = task => !task.manualOnly && (checkedHere.has(task.id) || uncheckedHere.has(task.id));
  const done = task => checkedHere.has(task.id) || (automatic(task.id) && !uncheckedHere.has(task.id));
  const count = tasks => `${tasks.filter(done).length}/${tasks.length}`;

  function source(task) {
    if (!automatic(task.id)) return checkedHere.has(task.id) ? '<small class="campaign-source">Manual</small>' : "";
    const fromTree = imported.has(task.id);
    const label = !done(task) ? "Unchecked here" : fromTree ? "Imported" : "Client.txt";
    const hint = fromTree
      ? "Present in the imported passive tree." + (logged.has(task.id) ? " Also detected in Client.txt." : "")
      : "Reward detected in Client.txt. Books are matched by zone. Uncheck to correct.";
    return `<small class="campaign-source" title="${hint}">${label}</small>`;
  }

  function group(zone, tasks, here) {
    const visible = hide.checked ? tasks.filter(task => !done(task)) : tasks;
    if (!here && !visible.length) return "";
    const rows = visible.map(task => `
      <label class="campaign-task">
        <input type="checkbox" value="${esc(task.id)}" ${done(task) ? "checked" : ""} />
        <span><strong>${esc(task.reward)}</strong>
          ${source(task)}
          <span class="campaign-action">${esc(task.action)}</span>
        </span>
      </label>`).join("");
    return `<section class="campaign-zone ${here ? "here" : ""}">
      <h3>${esc(zone)}${here ? " <small>Last zone</small>" : ""}
        <span>${tasks.length ? count(tasks) : ""}</span></h3>
      ${rows || `<div class="campaign-note">${tasks.length ? "All objectives here completed." : "No unlocks listed here."}</div>`}
    </section>`;
  }

  function render(resetScroll = false) {
    if (follow.checked && current) selected = current.act;
    const reset = $("campaign-auto");
    reset.disabled = !objectives.some(canReset);
    reset.title = reset.disabled ? "No manual changes on rewards that support automatic tracking" :
      "Review manual changes for this checklist across all acts";
    $("campaign-total").textContent = count(objectives) + " complete";
    $("campaign-acts").innerHTML = Array.from(acts, ([act, tasks]) =>
      `<button data-act="${act}" aria-pressed="${selected === act}">Act ${act}<span>${count(tasks)}</span></button>`
    ).join("");

    const here = current?.act === selected ? current.name : null;
    $("campaign-status").textContent = here ? "" :
      current ? `Last zone · Act ${current.act} · ${current.name}` :
      status.currentArea ? `${status.currentArea} · No campaign match` :
      status.watching ? "Waiting for a zone · Browse any act" :
      "Browse any act or set Client.txt in Hub → Characters & Settings.";

    const tasks = acts.get(selected);
    const groups = new Map();
    if (here) groups.set(here, []);
    for (const task of tasks) {
      const zone = task.zones.some(id => zones[id] === here) ? here : zones[task.zones[0]];
      if (!groups.has(zone)) groups.set(zone, []);
      groups.get(zone).push(task);
    }
    list.innerHTML = Array.from(groups, ([zone, items]) => group(zone, items, zone === here)).join("");
    if (tasks.every(done)) {
      list.insertAdjacentHTML("afterbegin", `<div class="campaign-complete">Act ${selected} complete</div>`);
    }
    if (resetScroll) list.scrollTop = 0;
    const fromLog = objectives.filter(task => logged.has(task.id) && !imported.has(task.id) && done(task)).length;
    const fromTree = objectives.filter(task => imported.has(task.id) && done(task)).length;
    $("campaign-save").textContent = !saved ? "Local storage unavailable. Changes may be lost." :
      storageKey === "campaign:v1:guest" ? `${fromLog} from Client.txt · Saved locally without a build` :
      `${fromLog} from Client.txt · ${fromTree} imported · Adjust checks here`;
  }

  $("campaign-acts").addEventListener("click", event => {
    const button = event.target.closest("button[data-act]");
    if (!button) return;
    selected = Number(button.dataset.act);
    follow.checked = false;
    render(true);
    $("campaign-acts").querySelector('[aria-pressed="true"]').focus();
  });
  follow.addEventListener("change", () => render(true));
  hide.addEventListener("change", () => render(true));
  list.addEventListener("change", event => {
    const { value, checked } = event.target;
    // Keep imported evidence separate so a refresh can update it without
    // replacing manual progress or restoring a reward the user dismissed.
    if (checked) {
      uncheckedHere.delete(value);
      if (!automatic(value)) checkedHere.add(value);
    } else {
      checkedHere.delete(value);
      if (automatic(value)) uncheckedHere.add(value);
    }
    saveProgress();
    render();
    list.querySelector(`input[value="${value}"]`)?.focus({ preventScroll: true });
  });

  function saveProgress() {
    try {
      localStorage.setItem(storageKey, JSON.stringify({
        checked: [...checkedHere], unchecked: [...uncheckedHere],
      }));
      saved = true;
    } catch {
      saved = false;
    }
  }

  function updateSelection() {
    const total = options.querySelectorAll("input").length;
    const n = options.querySelectorAll("input:checked").length;
    selectAll.checked = n === total;
    selectAll.indeterminate = n > 0 && n < total;
    apply.disabled = !n;
    apply.textContent = `Apply (${n})`;
  }

  $("campaign-auto").addEventListener("click", () => {
    options.innerHTML = objectives.filter(canReset).map(task => {
      const { id, zones: [zone] } = task;
      const confirmed = automatic(id);
      const effect = confirmed
        ? (done(task) ? "Stays checked" : "Will check") + (imported.has(id) ? " · Imported" : " · Client.txt")
        : (done(task) ? "Will uncheck" : "Stays unchecked") + " · No match yet";
      return `<label class="campaign-task">
        <input type="checkbox" value="${esc(id)}" ${confirmed ? "checked" : ""} />
        <span><strong>Act ${zone[1]} · ${esc(zones[zone])}</strong>
          <span class="campaign-action">${esc(task.reward)}</span>
          <span class="${confirmed ? "pos" : "campaign-unconfirmed"}">${effect}</span>
        </span>
      </label>`;
    }).join("");
    updateSelection();
    review.showModal();
    options.scrollTop = 0;
  });
  options.addEventListener("change", updateSelection);
  selectAll.addEventListener("change", () => {
    for (const input of options.querySelectorAll("input")) input.checked = selectAll.checked;
    updateSelection();
  });
  $("campaign-cancel").addEventListener("click", () => review.close());
  apply.addEventListener("click", () => {
    if (!review.open) return;
    for (const { value } of options.querySelectorAll("input:checked")) {
      checkedHere.delete(value);
      uncheckedHere.delete(value);
    }
    saveProgress();
    review.close();
    render();
  });

  return {
    update(gs = {}, buildId, activeLeague = "", rewards, logRewards) {
      const leagueChanged = league !== activeLeague;
      if (leagueChanged) {
        league = activeLeague;
        objectives = catalog.filter(task => !task.league || !league || league.includes(task.league));
        acts.clear();
        for (const task of objectives) {
          const act = Number(task.zones[0][1]);
          if (!acts.has(act)) acts.set(act, []);
          acts.get(act).push(task);
        }
      }
      const key = "campaign:v1:" + (buildId ? "build:" + buildId : "guest");
      const changed = key !== storageKey;
      const next = new Set(buildId ? rewards : []);
      const nextLog = new Set(logRewards);
      const rewardsChanged = next.size !== imported.size || [...next].some(id => !imported.has(id))
        || nextLog.size !== logged.size || [...nextLog].some(id => !logged.has(id));
      // Never apply a preview to another build or to stale evidence.
      if (review.open && (changed || leagueChanged || rewardsChanged)) review.close();
      imported = next;
      logged = nextLog;
      if (changed) {
        storageKey = key;
        try {
          const record = JSON.parse(localStorage.getItem(key) || "[]");
          // Original checklists stored an array of manually checked IDs.
          checkedHere = new Set(Array.isArray(record) ? record : record.checked);
          uncheckedHere = new Set(record.unchecked);
          saved = true;
        } catch {
          checkedHere = new Set();
          uncheckedHere = new Set();
          saved = false;
        }
      }
      const moved = gs.currentArea !== status.currentArea;
      if (!changed && !moved && !leagueChanged && !rewardsChanged && gs.watching === status.watching) return;
      status = gs;
      current = zoneByName.get(normalize(gs.currentArea || ""));
      render(changed || (moved && follow.checked));
    },
  };
};
