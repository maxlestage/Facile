// Facile, while you develop: reloads the page when `facile dev` started the
// server again (a file of the application changed). Pages only link this
// file under `facile dev`.
(() => {
  let first = null;
  const ask = () =>
    fetch("/_facile/live", { cache: "no-store" })
      .then((response) => (response.ok ? response.text() : Promise.reject()))
      .then((id) => {
        if (first === null) first = id;
        else if (id !== first) location.reload();
      })
      .catch(() => {})
      .finally(() => setTimeout(ask, 700));
  ask();
})();
