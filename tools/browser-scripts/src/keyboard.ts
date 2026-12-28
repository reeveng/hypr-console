const field = document.querySelector<HTMLInputElement>("#i")!;

export function reportInput() {
  const title = document.querySelector("title") ?? document.createElement("title");

  title.replaceChildren(`GOT[${field.value}]`);
  document.head.append(title);
}

field.focus();
field.addEventListener("input", reportInput);
