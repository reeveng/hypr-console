const field = document.querySelector<HTMLInputElement>("#i")!
field.focus()
field.addEventListener("input", () => {
  document.title = `GOT[${field.value}]`
})
