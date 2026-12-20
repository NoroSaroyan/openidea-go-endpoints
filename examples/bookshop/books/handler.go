package books

import (
	"fmt"
	"net/http"
)

type Handler struct{ catalog Catalog }

func (h *Handler) Show(w http.ResponseWriter, r *http.Request) {
	title, ok := h.catalog.Find(r.PathValue("id"))
	if !ok {
		http.NotFound(w, r)
		return
	}
	fmt.Fprintln(w, title)
}

func (h *Handler) Featured(w http.ResponseWriter, r *http.Request) {
	http.Redirect(w, r, "/v1/books/42", http.StatusTemporaryRedirect)
}
