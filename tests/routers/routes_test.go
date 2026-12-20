//go:build integration

package routers

import (
	_ "embed"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/gin-gonic/gin"
)

//go:embed requests.txt
var requests string

func TestDispatch(t *testing.T) {
	gin.SetMode(gin.TestMode)
	for line := range strings.Lines(requests) {
		fields := strings.Fields(line)
		if len(fields) == 0 || fields[0] == "#" {
			continue
		}
		if len(fields) != 5 {
			t.Fatalf("malformed fixture: %q", line)
		}
		name := strings.Join(fields[:3], " ")
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			req := httptest.NewRequest(fields[1], fields[2], nil)
			var resp *http.Response
			var err error
			switch fields[0] {
			case "fiber":
				resp, err = fiberRoutes().Test(req)
			case "fiber3":
				resp, err = fiber3Routes().Test(req)
			case "strict":
				resp, err = strictRoutes().Test(req)
			default:
				var h http.Handler
				switch fields[0] {
				case "http":
					h = standard()
				case "mux":
					h = gorillaRoutes()
				case "gin":
					h = ginRoutes()
				case "raw":
					h = ginRawRoutes()
				case "chi":
					h = chiRoutes()
				case "echo":
					h = echoRoutes()
				case "echo5":
					h = echo5Routes()
				default:
					t.Fatal("unknown router:", fields[0])
				}
				w := httptest.NewRecorder()
				h.ServeHTTP(w, req)
				resp = w.Result()
			}
			if err != nil {
				t.Fatal(err)
			}
			defer resp.Body.Close()
			for i, header := range []string{"X-Handler", "X-Middleware"} {
				want := strings.TrimPrefix(fields[i+3], "-")
				if got := resp.Header.Get(header); got != want {
					t.Errorf("status %d: %s = %q, want %q", resp.StatusCode, header, got, want)
				}
			}
		})
	}
}

//go:embed conflicts.txt
var conflicts string

func TestMethodTableFallback(t *testing.T) {
	router := gorillaRoutes()
	for path, methods := range map[string][]string{
		"/mux/editions/42": {"HEAD", "OPTIONS", "POST"},
		"/mux/checked":     {"HEAD", "OPTIONS", "PATCH"},
	} {
		for _, method := range methods {
			out := httptest.NewRecorder()
			router.ServeHTTP(out, httptest.NewRequest(method, path, nil))
			if out.Code != http.StatusMethodNotAllowed || out.Header().Get("X-Handler") != "" {
				t.Errorf("%s %s reached an application handler or returned status %d", method, path, out.Code)
			}
		}
	}
}

// Each pattern must work on its own. For a conflicting pair, both individual
// muxes must dispatch the witness, and registering both together must panic.
func TestServeMuxConflicts(t *testing.T) {
	t.Parallel()
	for line := range strings.Lines(conflicts) {
		if strings.HasPrefix(line, "#") {
			continue
		}
		parts := strings.Split(strings.TrimSpace(line), "|")
		if len(parts) != 3 {
			t.Fatalf("malformed fixture: %q", line)
		}
		t.Run(parts[0]+" vs "+parts[1], func(t *testing.T) {
			t.Parallel()
			want := parts[2] != "-"
			for _, pattern := range parts[:2] {
				mux := http.NewServeMux()
				mux.HandleFunc(pattern, standardItem)
				if want {
					method, target, _ := strings.Cut(parts[2], " ")
					w := httptest.NewRecorder()
					mux.ServeHTTP(w, httptest.NewRequest(method, target, nil))
					if w.Header().Get("X-Handler") != "standardItem" {
						t.Fatalf("%q did not dispatch to %q", parts[2], pattern)
					}
				}
			}
			mux := http.NewServeMux()
			mux.HandleFunc(parts[0], standardItem)
			defer func() {
				if got := recover() != nil; got != want {
					t.Errorf("registration panic = %t, want %t", got, want)
				}
			}()
			mux.HandleFunc(parts[1], standardItem)
		})
	}
}
