for (const form of document.querySelectorAll("[data-quiz]")) {
    form.addEventListener("submit", (event) => {
        event.preventDefault();
        const selected = form.querySelector("input:checked");
        if (selected) form.querySelector("output").textContent = selected.dataset.feedback;
    });
}
