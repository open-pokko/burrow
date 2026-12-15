// A small note in the corner of the page, telling the user what is going on and what is left to do.
// "Next step" lets them move on when the app didn't notice a step was done.
(step, title, text) => {
  let box = document.getElementById("pokko-help");
  if (box?.dataset.step === step && box.dataset.title === title) return true;
  box?.remove();
  const make = (tag, style, content) => {
    const element = document.createElement(tag);
    element.style.cssText = style;
    if (content) element.textContent = content;
    return element;
  };
  box = make("div", "position:fixed;left:16px;bottom:16px;z-index:2147483647;box-sizing:border-box;width:330px;max-width:calc(100vw - 32px);padding:18px;border-radius:20px;background:#18181C;color:#A1A1AA;border:1px solid #35353B;font:14px/1.5 Geist,system-ui,sans-serif;text-align:left;box-shadow:0 16px 40px rgba(0,0,0,.5)");
  box.id = "pokko-help";
  box.dataset.step = step;
  box.dataset.title = title;
  const button = make("button", "margin-top:14px;padding:8px 16px;border:0;border-radius:99px;background:#F4F4F5;color:#09090B;font:500 14px Geist,system-ui,sans-serif;cursor:pointer", /^fr/i.test(navigator.language) ? "C’est fait, étape suivante" : "Done, next step");
  button.type = "button";
  button.addEventListener("click", () => (box.dataset.next = step));
  box.append(make("div", "font-weight:600;font-size:15px;color:#F4F4F5;margin-bottom:4px", title), make("div", "", text), button);
  document.documentElement.append(box);
  return true;
}
