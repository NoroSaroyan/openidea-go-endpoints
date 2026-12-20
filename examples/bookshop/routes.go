package bookshop

import (
	"net/http"

	"example.test/bookshop/books"
)

func Routes() *http.ServeMux {
	mux := http.NewServeMux()
	api := http.NewServeMux()
	mux.Handle("/v1/", http.StripPrefix("/v1", api))
	books.Register(api)
	mux.HandleFunc("GET /health/{$}", func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusNoContent)
	})
	return mux
}
