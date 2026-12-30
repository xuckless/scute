// The page is whole without this: it adds the copy buttons, puts the visitor's own system first, and takes the
// controls off the film while there is no film.
// What the button says, and for how long after a press.
const SAID = { rest: "Copy", copied: "Copied", failed: "Selected", ms: 2000 };
// What a browser says it runs on, to the line that fits; the first match wins, and a phone fits none.
const SYSTEMS = [
  [/android|iphone|ipad/i, null],
  [/win/i, "windows"],
  [/mac|linux|x11/i, "unix"],
];

const platform = navigator.userAgentData?.platform || `${navigator.platform} ${navigator.userAgent}`;
const yours = SYSTEMS.find(([pattern]) => pattern.test(platform))?.[1];

for (const row of document.querySelectorAll(".commands li")) {
  const name = row.querySelector(".system");
  if (row.dataset.system === yours) {
    row.classList.add("yours");
    name.append(", your system");
    row.parentElement.prepend(row);
  }
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = SAID.rest;
  button.setAttribute("aria-describedby", name.id);
  button.setAttribute("aria-live", "polite");
  let rest;
  button.addEventListener("click", async () => {
    const line = row.querySelector("code");
    try {
      await navigator.clipboard.writeText(line.textContent);
      button.textContent = SAID.copied;
    } catch {
      getSelection().selectAllChildren(line);
      button.textContent = SAID.failed;
    }
    clearTimeout(rest);
    rest = setTimeout(() => (button.textContent = SAID.rest), SAID.ms);
  });
  row.append(button);
}

const film = document.querySelector("video");
fetch(film.getAttribute("src"), { method: "HEAD" }).then((answer) => {
  if (!answer.ok) film.removeAttribute("controls");
});
