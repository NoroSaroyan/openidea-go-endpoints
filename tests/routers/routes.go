//go:build integration

// Package routers exercises the same declarations through each real router
// and through Go Endpoints. Each handler leaves its name in a response header.
package routers

import (
	"net/http"

	"github.com/gin-gonic/gin"
	"github.com/go-chi/chi/v5"
	"github.com/go-chi/chi/v5/middleware"
	"github.com/gofiber/fiber/v2"
	v3 "github.com/gofiber/fiber/v3"
	"github.com/gorilla/mux"
	"github.com/labstack/echo/v4"
	v5 "github.com/labstack/echo/v5"
)

func standard() *http.ServeMux {
	m := http.NewServeMux()
	m.HandleFunc("GET api.example.test/standard/{id}", standardItem)
	m.HandleFunc("GET /caf%C3%A9/%7Bgo%7D", standardLiteral)
	m.HandleFunc("GET /blobs/a%2Fb", standardLiteral)
	m.HandleFunc("GET /objects/{tail...}", standardLiteral)
	m.HandleFunc("/status/{$}", standardLiteral)
	admin := http.NewServeMux()
	admin.HandleFunc("/users/{id}", standardItem)
	admin.HandleFunc("POST /hidden", standardItem)
	m.Handle("GET staff.example.test/admin/", http.StripPrefix("/admin", admin))
	private := http.NewServeMux()
	private.HandleFunc("GET /private/{id}", standardLiteral)
	private.HandleFunc("GET /elsewhere/{id}", standardLiteral)
	m.Handle("HEAD /private/", private)
	const base = "/versions"
	standardRoutes(m, http.MethodGet, base+"/public", standardItem)
	standardRoutes(m, http.MethodPost, base+"/staff", standardLiteral)
	m.Handle("/first/", http.StripPrefix("/first", makeRoutes("/editions", standardItem)))
	m.Handle("/second/", http.StripPrefix("/second", makeRoutes("/copies", standardLiteral)))
	return m
}

func standardRoutes(m *http.ServeMux, verb, prefix string, show http.HandlerFunc) {
	m.HandleFunc(verb+" "+prefix+"/{id}", show)
}

func makeRoutes(prefix string, show http.HandlerFunc) *http.ServeMux {
	m := http.NewServeMux()
	standardRoutes(m, http.MethodGet, prefix, show)
	return m
}

func standardItem(w http.ResponseWriter, _ *http.Request) {
	w.Header().Set("X-Handler", "standardItem")
}

func standardLiteral(w http.ResponseWriter, _ *http.Request) {
	w.Header().Set("X-Handler", "standardLiteral")
}

func gorillaRoutes() *mux.Router {
	r := mux.NewRouter()
	r.HandleFunc("/mux/files/{name}", muxItem).Methods("get", http.MethodPut).Name("file")
	r.Handle("/mux/any", http.HandlerFunc(muxItem))
	r.Methods("PATCH").Path("/mux/patch/{id}").HandlerFunc(muxItem)
	r.PathPrefix("/mux/assets/").Handler(http.HandlerFunc(muxItem))
	r.PathPrefix("/mux/public").Methods("GET").HandlerFunc(muxItem)
	r.Path("/mux/pages/{rest:.*}").HandlerFunc(muxItem)
	entry := r.NewRoute().Path("/mux/deferred")
	entry.HandlerFunc(muxItem)
	entry.Methods(http.MethodPost)
	api := r.Host("mux.example.test").PathPrefix("/mux/v1/").Methods("GET", "DELETE").Subrouter()
	addMuxRoutes(api, "/items", muxItem)
	byVerb(api, "/editions/{id:[0-9]+}", map[string]http.HandlerFunc{
		http.MethodGet: muxItem, "PATCH": muxChange, "DELETE": muxRemove,
	})
	byVerb(r, "/mux/editions/{id:[0-9]+}", map[string]http.HandlerFunc{
		"GET":             muxItem,
		"PATCH":           muxChange,
		http.MethodDelete: muxRemove,
	})
	for method, handler := range map[string]http.Handler{
		"GET":  muxAccess(http.HandlerFunc(muxItem)),
		"POST": http.HandlerFunc(muxChange),
	} {
		r.Handle("/mux/checked", handler).Methods(method)
	}
	r.Handle("/mux/checked", http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusMethodNotAllowed)
	}))
	api.Use(muxAccess)
	r.UseEncodedPath().HandleFunc("/mux/raw/{id}", muxItem).Methods(http.MethodGet)
	r.Use(trace)
	return r
}

func byVerb(r *mux.Router, path string, handlers map[string]http.HandlerFunc) {
	for method, h := range handlers {
		r.HandleFunc(path, h).Methods(method)
	}
	r.HandleFunc(path, rejectVerb)
}

func rejectVerb(w http.ResponseWriter, _ *http.Request) {
	http.Error(w, "unsupported method", http.StatusMethodNotAllowed)
}

func muxChange(w http.ResponseWriter, _ *http.Request) {
	w.Header().Set("X-Handler", "muxChange")
}

func muxRemove(w http.ResponseWriter, _ *http.Request) {
	w.Header().Set("X-Handler", "muxRemove")
}

func addMuxRoutes(r *mux.Router, path string, handler http.HandlerFunc) {
	group := r.PathPrefix(path).Subrouter()
	group.HandleFunc("/{id:[0-9]{2}}", handler).Methods("GET", "PATCH")
	group.Methods("DELETE").Path("/{id}").Handler(handler)
	group.HandleFunc("/status/{name}", handler)
}

func muxAccess(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("X-Middleware", w.Header().Get("X-Middleware")+",muxAccess")
		next.ServeHTTP(w, r)
	})
}

func muxItem(w http.ResponseWriter, _ *http.Request) {
	w.Header().Set("X-Handler", "muxItem")
}

func chiRoutes() chi.Router {
	r := chi.NewRouter()
	r.Route("/chi", func(r chi.Router) {
		r.Get("/", chiItem)
		r.With(trace).Get("/{id:[0-9]{2}}", chiItem)
		r.Get("/files/{name}", chiItem)
	})
	r.Route("/head", func(r chi.Router) {
		r.Use(middleware.GetHead)
		r.Get("/item", chiItem)
	})
	return r
}

func trace(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("X-Middleware", "trace")
		next.ServeHTTP(w, r)
	})
}

func chiItem(w http.ResponseWriter, r *http.Request) {
	if r.Method == "HEAD" && chi.RouteContext(r.Context()).RouteMethod == "GET" {
		w.Header().Set("X-Middleware", "middleware.GetHead")
	}
	w.Header().Set("X-Handler", "chiItem")
}

func ginRoutes() *gin.Engine {
	r := gin.New()
	g := r.Group("/gin", ginAuth)
	g.Match([]string{"GET", "PATCH"}, "/items/:id", ginItem)
	g.GET("/assets/*file", ginItem)
	ginSection(g, "/drafts", ginCheck, ginDraft)
	ginSection(g, "/published", ginCheck, ginItem)
	guard(g, ginCheck)
	g.GET("/after", ginItem)
	return r
}

func guard(group *gin.RouterGroup, check gin.HandlerFunc) {
	group.Use(check)
	group.GET("/inside", ginItem)
}

func ginSection(group *gin.RouterGroup, prefix string, check, show gin.HandlerFunc) {
	group.Group(prefix, check).GET("/:id", show)
}

func ginCheck(c *gin.Context) {
	c.Header("X-Middleware", c.Writer.Header().Get("X-Middleware")+",ginCheck")
	c.Next()
}

func ginDraft(c *gin.Context) { c.Header("X-Handler", "ginDraft") }

func ginRawRoutes() *gin.Engine {
	r := gin.New()
	configureGin(r)
	r.Group("/raw").GET("/:name", ginItem)
	return r
}

func configureGin(r *gin.Engine) { r.UseRawPath = true }

func ginAuth(c *gin.Context) { c.Header("X-Middleware", "ginAuth"); c.Next() }
func ginItem(c *gin.Context) { c.Header("X-Handler", "ginItem") }

func echoRoutes() *echo.Echo {
	e := echo.New()
	e.Group("/echo").GET("/:id", echoItem, echoAuth)
	return e
}

func echoAuth(next echo.HandlerFunc) echo.HandlerFunc {
	return func(c echo.Context) error {
		c.Response().Header().Set("X-Middleware", "echoAuth")
		return next(c)
	}
}

func echoItem(c echo.Context) error {
	c.Response().Header().Set("X-Handler", "echoItem")
	return c.NoContent(http.StatusOK)
}

func echo5Routes() *v5.Echo {
	e := v5.New()
	e.Group("/echo5").Match([]string{"GET", "PUT"}, "/:id", echo5Item)
	e.Use(echo5Auth)
	e.Pre(echo5Trace)
	return e
}

func echo5Auth(next v5.HandlerFunc) v5.HandlerFunc {
	return func(c *v5.Context) error {
		header := c.Response().Header()
		header.Set("X-Middleware", header.Get("X-Middleware")+",echo5Auth")
		return next(c)
	}
}

func echo5Trace(next v5.HandlerFunc) v5.HandlerFunc {
	return func(c *v5.Context) error {
		c.Response().Header().Set("X-Middleware", "echo5Trace")
		return next(c)
	}
}

func echo5Item(c *v5.Context) error {
	c.Response().Header().Set("X-Handler", "echo5Item")
	return c.NoContent(http.StatusOK)
}

func fiberRoutes() *fiber.App {
	a := fiber.New()
	s := fiber.New()
	s.Get("/items/:id?", fiberAuth, fiberItem)
	s.Add("GET", "/added", fiberItem)
	a.Mount("/f2", s)
	a.Use("/secure", fiberAuth)
	a.Get("/secure/token", fiberItem)
	a.Get("/public/token", fiberItem)
	a.Get("/securely", fiberItem)
	return a
}

func fiberAuth(c *fiber.Ctx) error { c.Set("X-Middleware", "fiberAuth"); return c.Next() }
func fiberItem(c *fiber.Ctx) error { c.Set("X-Handler", "fiberItem"); return nil }

func fiber3Routes() *v3.App {
	a := v3.New()
	s := v3.New()
	s.Group("/items").Get("/:id?", fiber3Auth, fiber3Item)
	a.Use("/f3", s)
	a.RouteChain("/updates/:id").Post(fiber3Item).Put(fiber3Item)
	a.Add([]string{"GET", "DELETE"}, "/f3files/*", fiber3Item)
	a.Use([]string{"/locked", "/members"}, fiber3Auth)
	a.Get("/locked/token", fiber3Item)
	a.Get("/members/token", fiber3Item)
	a.Get("/lockedout", fiber3Item)
	a.Get("/public3/token", fiber3Item)
	return a
}

func strictRoutes() *v3.App {
	a := v3.New(v3.Config{CaseSensitive: true, StrictRouting: true, DisableHeadAutoRegister: true})
	a.Group("/strict").Get("/Items", fiber3Item)
	return a
}

func fiber3Auth(c v3.Ctx) error { c.Set("X-Middleware", "fiber3Auth"); return c.Next() }
func fiber3Item(c v3.Ctx) error { c.Set("X-Handler", "fiber3Item"); return nil }
