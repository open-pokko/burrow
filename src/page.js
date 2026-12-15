// Runs inside the page: numbers what can be clicked or filled in, and reads the text.
(find, part, max) => {
  // Our own help bubble is not part of the page.
  const bubble = document.getElementById("pokko-help");
  const next = bubble?.dataset.next ?? null;
  if (bubble) bubble.style.display = "none";
  const TEXT_SIZE = 3500;
  // A click on one of these words commits to something.
  const sensitive = /\b(buy|purchase|pay|checkout|order|send|submit|delete|remove|confirm|publish|post|reply|subscribe|sign ?in|sign ?up|log ?in|register|donate|book now)\b|acheter|payer|commander|envoyer|supprimer|confirmer|publier|répondre|s['’]abonner|se connecter|connexion|s['’]inscrire|réserver|valider la commande/i;
  const clean = (t) => (t ?? "").replace(/\s+/g, " ").trim().slice(0, 80);
  document.querySelectorAll("[data-pokko]").forEach((e) => e.removeAttribute("data-pokko"));
  const found = [];
  const seen = new Set();
  const nodes = document.querySelectorAll('a[href], button, input:not([type="hidden"]), textarea, select, [role="button"], [role="link"], [role="tab"], [role="menuitem"], [role="combobox"], [role="option"], [role="radio"], [role="checkbox"], [role="switch"], [contenteditable="true"]');
  for (const node of nodes) {
    const box = node.getBoundingClientRect();
    if (box.width < 2 || box.height < 2 || getComputedStyle(node).visibility === "hidden" || node.disabled || node.closest("#pokko-help")) continue;
    const tag = node.tagName.toLowerCase();
    const type = (node.getAttribute("type") ?? "").toLowerCase();
    const role = node.getAttribute("role") ?? "";
    // Modern pages often name a control with another element.
    const labelledBy = (node.getAttribute("aria-labelledby") ?? "").split(" ").map((id) => document.getElementById(id)?.innerText ?? "").join(" ").trim();
    const field = tag === "textarea" || tag === "select" || node.isContentEditable || (tag === "input" && !["button", "submit", "checkbox", "radio", "image", "reset"].includes(type));
    const name = clean(node.getAttribute("aria-label") || node.labels?.[0]?.innerText || labelledBy || (field ? node.placeholder || node.name : node.innerText || node.value) || node.title || node.querySelector("img")?.alt);
    if (!name && !field) continue;
    const href = tag === "a" ? node.href : "";
    const key = `${tag}|${name}|${href}`;
    if (href && seen.has(key)) continue;
    seen.add(key);
    const form = node.closest("form");
    const post = !!form && (form.getAttribute("method") ?? "").toLowerCase() === "post";
    const secret = !!form?.querySelector('input[type="password"]');
    const submits = !!form && ((tag === "button" && (type === "" || type === "submit")) || type === "submit" || type === "image");
    const personal = ["password", "email", "tel", "file"].includes(type) || /^cc-|password/.test(node.getAttribute("autocomplete") ?? "");
    const ref = found.length + 1;
    node.setAttribute("data-pokko", String(ref));
    found.push({
      ref,
      kind: ["option", "radio"].includes(role) || type === "radio" ? "choix" : ["checkbox", "switch"].includes(role) || type === "checkbox" ? "case" : role === "combobox" || tag === "select" ? "liste" : field ? "champ" : tag === "a" ? "lien" : "bouton",
      name: name || type || "sans nom",
      click: (submits && (post || secret)) || (tag !== "a" && sensitive.test(name)) || (tag === "a" && name.length < 30 && sensitive.test(name)),
      type: personal || secret,
      post,
    });
    if (found.length >= 400) break;
  }

  const main = document.querySelector('main, [role="main"], #content');
  const body = main && main.innerText.length > 400 ? main : document.body;
  const text = (body?.innerText ?? "").replace(/[ \t]+/g, " ").replace(/\n\s*\n+/g, "\n").trim();
  const wanted = find.trim().toLowerCase();
  let excerpt = text.slice((part - 1) * TEXT_SIZE, part * TEXT_SIZE);
  let shown = found;
  if (wanted) {
    const lines = text.split("\n");
    const keep = new Set();
    lines.forEach((line, i) => line.toLowerCase().includes(wanted) && [i - 1, i, i + 1].forEach((n) => keep.add(n)));
    excerpt = lines.filter((_, i) => keep.has(i)).join("\n").slice(0, TEXT_SIZE) || `« ${find} » n'apparaît pas sur cette page.`;
    shown = found.filter((e) => e.name.toLowerCase().includes(wanted));
  }
  // Is a "prove you are human" check in the way? The small badge some sites keep in a corner doesn't count.
  const checks = 'iframe[src*="recaptcha/api2"], iframe[src*="recaptcha/enterprise"], iframe[src*="hcaptcha.com"], iframe[src*="challenges.cloudflare.com"], .cf-turnstile, #challenge-form';
  const captcha =
    [...document.querySelectorAll(checks)].some((e) => {
      const box = e.getBoundingClientRect();
      return box.width > 100 && box.height > 50 && !e.closest(".grecaptcha-badge") && !(e.src ?? "").includes("size=invisible") && getComputedStyle(e).visibility !== "hidden";
    }) || /^(just a moment|un instant)|are you a robot|êtes-vous un robot|unusual traffic|trafic exceptionnel/i.test(`${document.title}\n${text.slice(0, 300)}`);
  // Access keys on the page, wherever they are: new ones are often in a read-only field, which is not
  // part of the page's text. The server hides them from the model.
  const key = /\b(github_pat_|gh[pousr]_|ntn_|secret_|lin_api_|BSA|sk-|hf_|xox[abprs]-|GOCSPX-)[\w-]{20,}|\b\d+-[a-z0-9]+\.apps\.googleusercontent\.com\b/g;
  const fields = [...document.querySelectorAll("input[readonly], input[type=text], input:not([type])")].map((e) => e.value);
  // The whole page: dialogs are often outside of its main part.
  const values = [...new Set([document.body?.innerText ?? "", ...fields].join(" ").match(key) ?? [])];

  // Is the site waiting for the user to sign in?
  const asks = [...document.querySelectorAll('input[type=password], input[type=email], input[autocomplete=username], input[autocomplete=one-time-code], input[name*=otp i]')].some((e) => {
    const box = e.getBoundingClientRect();
    return box.width > 20 && box.height > 5 && getComputedStyle(e).visibility !== "hidden";
  });
  const login =
    /\/(two-factor|2fa|checkpoint)\b/i.test(location.pathname) ||
    (asks && /log[-_ ]?in|sign[-_ ]?in|connexion|se connecter|authentif|\bauth\b|confirm access|\baccounts\./i.test(`${location.hostname}${location.pathname} ${document.title}`));
  if (bubble) bubble.style.display = "";
  return {
    next,
    captcha,
    login,
    values,
    url: location.href,
    title: document.title.slice(0, 120),
    text: excerpt,
    more: !wanted && text.length > part * TEXT_SIZE ? `Page longue (${Math.ceil(text.length / TEXT_SIZE)} parties). Relis avec find (un mot) ou part.` : null,
    elements: shown.slice(0, max).map((e) => `[${e.ref}] ${e.kind} « ${e.name} »`),
    all: found,
  };
}
