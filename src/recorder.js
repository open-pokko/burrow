// Runs in every page while the user teaches a task: notes what they click and type, by the name of the
// element (the way the Pok sees the page), so the steps can be played back later. A password is never noted.
() => {
  if (window !== window.top || window.__pokkoRecording === true) return;
  window.__pokkoRecording = true;
  const page = __PAGE__;
  const live = () => window.__pokkoRecording === true && typeof window.pokkoRecord === "function";
  const send = (step) => live() && window.pokkoRecord(JSON.stringify(step));

  // The element (as numbered for the Pok) that holds `node`, with its name and its rank among the same ones.
  const describe = (node) => {
    const { all } = page("", 1, 1);
    const holder = node?.closest?.("[data-pokko]");
    const entry = holder && all.find((e) => e.ref === Number(holder.getAttribute("data-pokko")));
    if (!entry) return null;
    const nth = all.slice(0, all.indexOf(entry)).filter((e) => e.name === entry.name && e.kind === entry.kind).length;
    return { holder, kind: entry.kind, name: entry.name, nth };
  };

  const isText = (e) => e.tagName === "TEXTAREA" || (e.tagName === "INPUT" && !["button", "submit", "checkbox", "radio", "image", "reset", "file", "range", "color"].includes((e.type ?? "").toLowerCase()));
  const typed = new WeakMap();
  const noted = (text) => send({ action: "note", text });

  const record = (field, submit) => {
    if (field.tagName === "INPUT" && field.type === "password") return noted("Un mot de passe n'est jamais enregistré : le navigateur garde ta session.");
    const value = field.tagName === "SELECT" ? field.selectedOptions[0]?.text.trim() ?? "" : field.isContentEditable ? field.innerText.trim() : field.value;
    // The same text twice is one step; pressing Enter on text already noted only adds the Enter.
    const before = typed.get(field);
    if (before && before.value === value && (before.submit || !submit)) return;
    typed.set(field, { value, submit });
    const at = describe(field);
    if (at) send({ action: "type", kind: at.kind, name: at.name, nth: at.nth, text: value, submit });
  };

  addEventListener("click", (event) => {
    if (!event.isTrusted || !live()) return;
    const node = event.target instanceof Element ? event.target : null;
    const at = node && describe(node);
    // Clicking into a field is not a step: what is typed there is.
    if (!at || at.kind === "champ" || at.kind === "liste") return;
    send({ action: "click", kind: at.kind, name: at.name, nth: at.nth });
  }, true);

  addEventListener("change", (event) => {
    if (!event.isTrusted || !live()) return;
    const field = event.target;
    if (field instanceof Element && (isText(field) || field.tagName === "SELECT")) record(field, false);
  }, true);

  addEventListener("keydown", (event) => {
    if (!event.isTrusted || !live() || event.key !== "Enter" || event.isComposing) return;
    const field = event.target;
    if (field instanceof Element && field.tagName === "INPUT" && isText(field)) record(field, true);
  }, true);

  addEventListener("focusout", (event) => {
    const field = event.target;
    if (live() && field instanceof Element && field.isContentEditable) record(field, false);
  }, true);

  // A small red note in the corner, so it is clear the window is being recorded.
  const show = () => {
    if (!live() || document.getElementById("pokko-rec")) return;
    const box = document.createElement("div");
    box.id = "pokko-rec";
    box.style.cssText = "position:fixed;right:16px;bottom:16px;z-index:2147483647;display:flex;align-items:center;gap:8px;padding:8px 14px;border-radius:99px;background:#18181C;color:#F4F4F5;font:500 13px Geist,system-ui,sans-serif;box-shadow:0 0 0 1px #2c2c32;pointer-events:none";
    const dot = document.createElement("span");
    dot.style.cssText = "width:9px;height:9px;border-radius:50%;background:#F87171";
    const label = document.createElement("span");
    const french = /^fr/i.test(navigator.language);
    const started = Date.now();
    const tick = () => {
      if (!box.isConnected || !live()) return;
      const seconds = Math.floor((Date.now() - started) / 1000);
      label.textContent = `${french ? "Je regarde et j'apprends" : "Watching and learning"} · ${String(Math.floor(seconds / 60)).padStart(2, "0")}:${String(seconds % 60).padStart(2, "0")}`;
      setTimeout(tick, 1000);
    };
    box.append(dot, label);
    document.documentElement.append(box);
    tick();
  };
  if (document.readyState === "loading") addEventListener("DOMContentLoaded", show);
  else show();
}
