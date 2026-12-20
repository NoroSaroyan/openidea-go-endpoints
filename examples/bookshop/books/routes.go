package books

import "net/http"

const collection = "/books"

func Register(mux *http.ServeMux) {
	h := &Handler{}
	mux.Handle(http.MethodGet+" "+collection+"/{id}", withVersion(http.HandlerFunc(h.Show)))
	mux.HandleFunc("GET "+collection+"/featured", h.Featured)
}

func withVersion(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("X-Books-Version", "1")
		next.ServeHTTP(w, r)
	})
}
