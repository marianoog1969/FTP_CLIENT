// Prototipo: mejoras 34 a 45, para verlas en el programa y elegir. Cada una se enciende por su número,
// en `localStorage.ideas` («34,45» o «todas»). Las que se elijan perderán este interruptor.
const chosen = (localStorage.getItem("ideas") ?? "").split(",").map((n) => n.trim());

export const idea = (number: number) => chosen.includes("todas") || chosen.includes(String(number));

// Para que los estilos sepan cuáles hay.
for (let n = 34; n <= 45; n++) document.documentElement.classList.toggle(`idea-${n}`, idea(n));
