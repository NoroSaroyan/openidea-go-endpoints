package books

type Catalog struct{ repo Repository }

func (c Catalog) Find(id string) (string, bool) {
	return c.repo.Lookup(id)
}

type Repository struct{}

func (Repository) Lookup(id string) (string, bool) {
	return "The Art of Navigation", id == "42"
}
