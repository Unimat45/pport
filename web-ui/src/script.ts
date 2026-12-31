import { ws } from "./global";

import "./styles.css";

const switches = document.querySelectorAll(".switch");
const pins: HTMLDivElement[] = Array.from(document.querySelectorAll(".pin"));

ws.addEventListener("parallelError", ({ detail }) => {
    alert(detail);
})

ws.addEventListener("parallel", ({ detail: { parallel } }) => {
	for (let i = 0; i < 8; i++) {
		const p = parallel.pins[i];
        pins[i].style.display = p.enabled ? "" : "none";

		const lbl = pins[i].querySelector(".label")!;
		lbl.textContent = p.label;
		const _switch = pins[i].querySelector(".switch")! as HTMLElement;
		if (p.state) {
			_switch.setAttribute("data-on", "");
		} else {
			_switch.removeAttribute("data-on");
		}
	}
});

switches.forEach((s, i) => {
	s.addEventListener("click", () => {
		const state = s.hasAttribute("data-on");
		ws.setPin(i + 2, !state);
	});
});
