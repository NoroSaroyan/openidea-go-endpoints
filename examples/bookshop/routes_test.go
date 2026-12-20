package bookshop_test

import (
	"net/http/httptest"
	"testing"

	"example.test/bookshop"
)

func TestRoutes(t *testing.T) {
	t.Parallel()
	for _, tt := range []struct {
		name, method, path string
		status             int
		version            string
	}{
		{"id", "GET", "/v1/books/42?format=text", 200, "1"},
		{"implicit HEAD", "HEAD", "/v1/books/42", 200, "1"},
		{"static wins", "GET", "/v1/books/featured", 307, ""},
		{"wrong method", "POST", "/v1/books/42", 405, ""},
		{"missing mount prefix", "GET", "/books/42", 404, ""},
		{"exact slash", "GET", "/health/", 204, ""},
		{"not a subtree", "GET", "/health/more", 404, ""},
	} {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			w := httptest.NewRecorder()
			bookshop.Routes().ServeHTTP(w, httptest.NewRequest(tt.method, tt.path, nil))
			if w.Code != tt.status || w.Header().Get("X-Books-Version") != tt.version {
				t.Fatalf("got status %d and version %q, want %d and %q", w.Code, w.Header().Get("X-Books-Version"), tt.status, tt.version)
			}
		})
	}
}
