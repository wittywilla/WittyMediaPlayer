package main

import (
	"encoding/json"
	"os"

	"github.com/wittywilla/wittymediaplayer/engine/internal/pages"
	"github.com/wittywilla/wittymediaserver/pkg/sdui"
)

type item struct {
	Request pages.Request  `json:"request"`
	Modules []pages.Module `json:"modules"`
	Drives  []pages.Drive  `json:"drives"`
}

func main() {
	if len(os.Args) > 1 && os.Args[1] == "catalog" {
		c := sdui.Catalog()
		type cs struct{ Style, Shape, Aspect string }
		var styles []cs
		for _, s := range c.CardStyles {
			styles = append(styles, cs{s.Style, s.Shape, s.Aspect})
		}
		type comp struct{ Type, Focus string }
		var comps []comp
		for _, s := range c.Components {
			comps = append(comps, comp{s.Type, s.Focus})
		}
		json.NewEncoder(os.Stdout).Encode(map[string]any{"styles": styles, "components": comps, "remote": c.Remote, "revision": sdui.CatalogRevision, "version": sdui.SchemaVersion})
		return
	}
	var in []item
	if err := json.NewDecoder(os.Stdin).Decode(&in); err != nil {
		panic(err)
	}
	var out []json.RawMessage
	for _, it := range in {
		it.Request.Modules, it.Request.Drives = it.Modules, it.Drives
		raw, err := pages.Render(it.Request)
		if err != nil {
			raw, _ = json.Marshal(map[string]string{"error": err.Error()})
		}
		out = append(out, raw)
	}
	json.NewEncoder(os.Stdout).Encode(out)
}
