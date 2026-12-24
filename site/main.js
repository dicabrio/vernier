// Playable two-panel demo plus the latest release on the download button. No tracking, no external scripts.
const panes = [
  [
    { name: "Facturen", dir: true },
    { name: "Foto's 2026", dir: true },
    { name: "jaarverslag.pdf", size: "2,4 MB" },
    { name: "notities.md", size: "8 kB" },
    { name: "offerte-v3.docx", size: "61 kB" },
    { name: "planning.numbers", size: "312 kB" },
    { name: "logo.svg", size: "14 kB" },
  ],
  [
    { name: "Oud", dir: true },
    { name: "export.csv", size: "1,1 MB" },
  ],
];
const state = { side: 0, cursor: [2, 0], marked: [new Set(), new Set()], fresh: null, folders: 0 };
const demo = document.getElementById("demo");
const status = document.getElementById("status");
const lists = [...demo.querySelectorAll(".pane ul")];
const paneEls = [...demo.querySelectorAll(".pane")];

function render() {
  paneEls.forEach((el, side) => el.classList.toggle("active", side === state.side));
  lists.forEach((ul, side) => {
    ul.replaceChildren(...panes[side].map((item, i) => {
      const li = document.createElement("li");
      li.className = [item.dir && "dir", i === state.cursor[side] && "cursor", state.marked[side].has(item.name) && "marked", state.fresh === `${side}/${item.name}` && "fresh"].filter(Boolean).join(" ");
      const name = document.createElement("span");
      name.className = "name";
      name.textContent = item.name;
      const size = document.createElement("span");
      size.className = "size";
      size.textContent = item.dir ? "—" : item.size;
      li.append(name, size);
      return li;
    }));
  });
}

function selection(side) {
  const marked = panes[side].filter((item) => state.marked[side].has(item.name));
  const current = panes[side][state.cursor[side]];
  return marked.length ? marked : current ? [current] : [];
}

function label(items) {
  return items.length === 1 ? `“${items[0].name}”` : `${items.length} items`;
}

function transfer(moving) {
  const from = state.side, to = 1 - from;
  const items = selection(from);
  if (!items.length) return say("Niets geselecteerd.");
  for (const item of items) {
    if (!panes[to].some((other) => other.name === item.name)) panes[to].push({ ...item });
    state.fresh = `${to}/${item.name}`;
  }
  if (moving) {
    panes[from] = panes[from].filter((item) => !items.includes(item));
    state.cursor[from] = Math.min(state.cursor[from], Math.max(panes[from].length - 1, 0));
  }
  state.marked[from].clear();
  say(`${label(items)} ${moving ? "verplaatst" : "gekopieerd"} naar ${to ? "~/Backup" : "~/Documenten"}.`);
}

function say(text) {
  status.textContent = text;
}

const actions = {
  Tab() { state.side = 1 - state.side; say(`Actief paneel: ${state.side ? "rechts" : "links"}.`); },
  ArrowLeft() { state.side = 0; },
  ArrowRight() { state.side = 1; },
  ArrowUp() { state.cursor[state.side] = Math.max(0, state.cursor[state.side] - 1); },
  ArrowDown() { state.cursor[state.side] = Math.min(panes[state.side].length - 1, state.cursor[state.side] + 1); },
  " "() {
    const item = panes[state.side][state.cursor[state.side]];
    if (!item) return;
    const marks = state.marked[state.side];
    marks.has(item.name) ? marks.delete(item.name) : marks.add(item.name);
    actions.ArrowDown();
    say(`${marks.size} gemarkeerd.`);
  },
  F5() { transfer(false); },
  F6() { transfer(true); },
  F7() {
    state.folders += 1;
    const name = state.folders === 1 ? "Nieuwe map" : `Nieuwe map ${state.folders}`;
    panes[state.side].unshift({ name, dir: true });
    state.cursor[state.side] = 0;
    state.fresh = `${state.side}/${name}`;
    say(`“${name}” gemaakt.`);
  },
  F8() {
    const items = selection(state.side);
    if (!items.length) return say("Niets geselecteerd.");
    panes[state.side] = panes[state.side].filter((item) => !items.includes(item));
    state.marked[state.side].clear();
    state.cursor[state.side] = Math.min(state.cursor[state.side], Math.max(panes[state.side].length - 1, 0));
    say(`${label(items)} naar de prullenmand.`);
  },
};

function run(key) {
  const action = actions[key];
  if (!action) return false;
  state.fresh = null;
  action();
  demo.classList.add("touched");
  render();
  const button = demo.querySelector(`.fkeys button[data-key="${CSS.escape(key)}"]`);
  if (button) {
    button.classList.add("pressed");
    setTimeout(() => button.classList.remove("pressed"), 160);
  }
  return true;
}

demo.addEventListener("keydown", (event) => {
  if (event.target !== demo) return;
  if (event.key === "Escape") {
    // Leave the demo: hand focus to the next section so Tab-trapping never strands a keyboard user.
    document.getElementById("functies").setAttribute("tabindex", "-1");
    document.getElementById("functies").focus();
    return;
  }
  if (event.metaKey || event.ctrlKey || event.altKey || (event.key === "Tab" && event.shiftKey)) return;
  if (run(event.key)) event.preventDefault();
});
demo.querySelectorAll(".fkeys button").forEach((button) => {
  button.addEventListener("click", () => run(button.dataset.key));
});
render();

// Latest release: version in the meta line, direct link to the zip when there is one.
fetch("https://api.github.com/repos/dicabrio/vernier/releases/latest", { headers: { Accept: "application/vnd.github+json" } })
  .then((response) => (response.ok ? response.json() : null))
  .then((release) => {
    const meta = document.getElementById("release");
    if (!release) {
      meta.textContent = "Nog geen release gepubliceerd · Apple Silicon · macOS 12 of nieuwer";
      return;
    }
    const zip = (release.assets || []).find((asset) => asset.name.endsWith(".zip"));
    if (zip) document.getElementById("download").href = zip.browser_download_url;
    meta.textContent = `Versie ${release.tag_name.replace(/^v/, "")} · Apple Silicon · macOS 12 of nieuwer`;
  })
  .catch(() => {});
