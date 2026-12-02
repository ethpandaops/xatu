// Package chmigrations embeds the ClickHouse migration sets. Each top-level
// directory is one golang-migrate set.
package chmigrations

import "embed"

//go:embed */*.sql
var FS embed.FS
