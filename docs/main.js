// Latest release on the download button. No tracking, no external scripts.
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
