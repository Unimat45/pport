import { ws } from "./global";
import type { Timing } from "./Socket";

import "./settings.css";

const STATES = ["Éteint", "Allumé"] as const;

/* Elements */
const state = document.getElementById("state");
const add_timing = document.querySelector(".add-timing");
const timings_wrapper = document.querySelector(".timings");
const title = document.getElementById("title") as HTMLElement;
const save_btn = document.querySelector(".save-timing") as HTMLButtonElement;
const timing_template = document.getElementById("tm-temp") as HTMLTemplateElement;

/* Helpers */
// Physical pin number, 2 to 9
const pin = parseInt(new URLSearchParams(location.search).get("pin") || "2");
const pad = (n: number) => new String(n).padStart(2, "0");

ws.addEventListener("parallelError", ({ detail }) => {
    alert(detail);
});

ws.addEventListener("parallel", ({ detail: { parallel } }) => {
    if (state == null) return;
    const p = parallel.pins.find((p) => p.pin === pin);
    if (p == null) return;

    title.querySelector("span")!.textContent = p.label;
    state.classList.toggle("click", p.state);
    state.textContent = STATES[Number(p.state)];

    timings_wrapper?.querySelectorAll(".timing").forEach((e) => e.remove());

    for (const t of p.timings) {
        const temp_clone = timing_template.content.cloneNode(true) as HTMLDivElement;

        const day1 = temp_clone.querySelector(".day1") as HTMLSelectElement;
        const month1 = temp_clone.querySelector(".month1") as HTMLSelectElement;
        const day2 = temp_clone.querySelector(".day2") as HTMLSelectElement;
        const month2 = temp_clone.querySelector(".month2") as HTMLSelectElement;

        month1.addEventListener("change", () => {
            loadDaysInMonth(parseInt(month1.value), day1);
        });

        month2.addEventListener("change", () => {
            loadDaysInMonth(parseInt(month2.value), day2);
        });

        loadDaysInMonth(1, day1);
        loadDaysInMonth(1, day2);

        loadDaysInMonth(t.from.month, day1);
        loadDaysInMonth(t.to.month, day2);

        day1.value = t.from.day + "";
        month1.value = t.from.month + "";
        day2.value = t.to.day + "";
        month2.value = t.to.month + "";

        (temp_clone.querySelector(".state") as HTMLInputElement).value = t.state ? "1" : "0";
        (temp_clone.querySelector(".time") as HTMLInputElement).value = `${pad(t.hour)}:${pad(t.minute)}`;
        temp_clone.querySelector(".delete")?.addEventListener("click", (e) => {
            const target = e.target as HTMLElement;
            target.parentElement?.remove();
        });
        timings_wrapper?.insertBefore(temp_clone, add_timing);
    }
});

title.addEventListener("click", () => {
    const span = document.querySelector("span")!;
    const input = document.querySelector("input")!;

    const v = span.textContent;
    input.value = v || "";
    title.dataset.edit = "true";
});

title.querySelector("input")?.addEventListener("blur", () => {
    const input = document.querySelector("input")!;

    const v = input.value;
    title.dataset.edit = "false";

    ws.setLabel(pin, v);
});

save_btn.addEventListener("click", () => {
    const timings: Timing[] = [];

    for (const t of document.querySelectorAll(".timing")) {
        const day1 = t.querySelector(".day1") as HTMLSelectElement;
        const month1 = t.querySelector(".month1") as HTMLSelectElement;
        const day2 = t.querySelector(".day2") as HTMLSelectElement;
        const month2 = t.querySelector(".month2") as HTMLSelectElement;
        const time = (t.querySelector(".time") as HTMLInputElement).value;

        if (time === "") {
            alert("Chaque minuterie doit avoir une heure.");
            return;
        }

        const [hh, mm] = time.split(":").map((n) => parseInt(n));

        timings.push({
            from: { day: parseInt(day1.value), month: parseInt(month1.value) },
            to: { day: parseInt(day2.value), month: parseInt(month2.value) },
            hour: hh,
            minute: mm,
            state: (t.querySelector(".state") as HTMLSelectElement).value === "1",
        });
    }

    // One message: either everything is saved or nothing is.
    ws.setTimings(pin, timings);
});

state?.addEventListener("click", () => {
    const isOn = state.classList.contains("click");
    ws.setPin(pin, !isOn);
});

add_timing?.addEventListener("click", () => {
    const temp_clone = timing_template.content.cloneNode(true) as HTMLDivElement;

    temp_clone.querySelector(".delete")?.addEventListener("click", (e) => {
        const target = e.target as HTMLElement;
        target.parentElement?.remove();
    });

    const month1 = temp_clone.querySelector(".month1") as HTMLSelectElement;
    const month2 = temp_clone.querySelector(".month2") as HTMLSelectElement;
    const date1 = temp_clone.querySelector(".day1") as HTMLSelectElement;
    const date2 = temp_clone.querySelector(".day2") as HTMLSelectElement;

    month1.addEventListener("change", () => {
        loadDaysInMonth(parseInt(month1.value), date1);
    });

    month2.addEventListener("change", () => {
        loadDaysInMonth(parseInt(month2.value), date2);
    });

    loadDaysInMonth(1, date1);
    loadDaysInMonth(1, date2);

    timings_wrapper?.insertBefore(temp_clone, add_timing);
});

function loadDaysInMonth(month: number, recipient: HTMLSelectElement) {
    const dt = new Date(2000, month, 0);

    [...recipient.children].forEach((e) => e.remove());

    for (let i = 1; i <= dt.getDate(); i++) {
        const opt = document.createElement("option");

        opt.value = i + "";
        opt.innerText = i + "";

        recipient.append(opt);
    }
}
