package providercatalog

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"

	jsonschema "github.com/santhosh-tekuri/jsonschema/v6"
)

const (
	SchemaFile  = "catalog.schema.json"
	CatalogFile = "catalog.json"
)

const schemaURL = "https://oxap.invalid/providers/" + SchemaFile

type Catalog struct {
	Providers []Provider
}

type HeaderValue struct {
	Literal *string
	Env     string
}

func ResolveHeaders(catalog Catalog, env []EnvironmentValue, id string) (map[string]string, error) {
	row, ok := findProvider(catalog, id)
	if !ok {
		return nil, nil
	}
	headers := make(map[string]string, len(row.Headers))
	for name, source := range row.Headers {
		if source.Literal != nil {
			headers[name] = *source.Literal
			continue
		}
		value := ""
		for _, item := range env {
			if item.Name == source.Env {
				value = item.Value
				break
			}
		}
		if value == "" {
			return nil, errors.New("a required provider header environment variable is missing or empty")
		}
		headers[name] = value
	}
	return headers, nil
}

func (h *HeaderValue) UnmarshalJSON(data []byte) error {
	var literal string
	if len(data) > 0 && data[0] == '"' {
		if err := json.Unmarshal(data, &literal); err != nil {
			return err
		}
		*h = HeaderValue{Literal: &literal}
		return nil
	}
	var source map[string]json.RawMessage
	if err := json.Unmarshal(data, &source); err != nil || len(source) != 1 {
		return errors.New("header value must be a string or an environment reference")
	}
	var env string
	if err := json.Unmarshal(source["env"], &env); err != nil || env == "" {
		return errors.New("header environment reference must be nonempty")
	}
	*h = HeaderValue{Env: env}
	return nil
}

func (h HeaderValue) MarshalJSON() ([]byte, error) {
	if h.Literal != nil {
		return json.Marshal(*h.Literal)
	}
	return json.Marshal(struct {
		Env string `json:"env"`
	}{Env: h.Env})
}

type Provider struct {
	ID               string                 `json:"id"`
	DisplayName      string                 `json:"display_name,omitempty"`
	Auth             []string               `json:"auth,omitempty"`
	Offering         string                 `json:"offering,omitempty"`
	Status           string                 `json:"status,omitempty"`
	CredentialEnv    []string               `json:"credential_env,omitempty"`
	BaseURLEnv       []string               `json:"base_url_env,omitempty"`
	RegionEnv        string                 `json:"region_env,omitempty"`
	DefaultRegion    string                 `json:"default_region,omitempty"`
	Wires            []string               `json:"wires,omitempty"`
	BaseURLSource    string                 `json:"base_url_source,omitempty"`
	Endpoints        []Endpoint             `json:"endpoints,omitempty"`
	Headers          map[string]HeaderValue `json:"headers,omitempty"`
	ModelsPath       string                 `json:"models_endpoint,omitempty"`
	ModelsDev        string                 `json:"models_dev,omitempty"`
	CredentialGroup  string                 `json:"credential_group,omitempty"`
	ContextWindow    int                    `json:"context_window,omitempty"`
	MaxContextWindow int                    `json:"max_context_window,omitempty"`
	MaxTokens        int                    `json:"max_tokens,omitempty"`
	Models           []Model                `json:"models,omitempty"`
	OAuthOrigin      *OAuthOrigin           `json:"oauth_origin,omitempty"`
	Usage            *Usage                 `json:"usage,omitempty"`
	Docs             string                 `json:"docs,omitempty"`
}

type Model struct {
	ID               string `json:"id"`
	Name             string `json:"name,omitempty"`
	ContextWindow    int    `json:"context_window,omitempty"`
	MaxContextWindow int    `json:"max_context_window,omitempty"`
	MaxTokens        int    `json:"max_tokens,omitempty"`
}

type Endpoint struct {
	Wire           string `json:"wire"`
	BaseURL        string `json:"base_url"`
	Region         string `json:"region,omitempty"`
	CarriesVersion bool   `json:"carries_version,omitempty"`
	SessionHeader  string `json:"session_header,omitempty"`
}

type Usage struct {
	URL   string `json:"url"`
	Shape string `json:"shape"`
}

type OAuthOrigin struct {
	Exact                    []string `json:"exact,omitempty"`
	Domain                   string   `json:"domain,omitempty"`
	CredentialDeclaresOrigin bool     `json:"credential_declares_origin,omitempty"`
}

func Load(files fs.FS) (Catalog, error) {
	schema, err := CompileSchema(files)
	if err != nil {
		return Catalog{}, err
	}
	data, err := fs.ReadFile(files, CatalogFile)
	if err != nil {
		return Catalog{}, fmt.Errorf("read %s: %w", CatalogFile, err)
	}
	catalog, err := Parse(schema, CatalogFile, data)
	if err != nil {
		return Catalog{}, err
	}
	if len(catalog.Providers) == 0 {
		return Catalog{}, errors.New("the provider catalog holds no provider")
	}
	return catalog, nil
}

func CompileSchema(files fs.FS) (*jsonschema.Schema, error) {
	data, err := fs.ReadFile(files, SchemaFile)
	if err != nil {
		return nil, fmt.Errorf("read %s: %w", SchemaFile, err)
	}
	document, err := jsonschema.UnmarshalJSON(bytes.NewReader(data))
	if err != nil {
		return nil, fmt.Errorf("decode %s: %w", SchemaFile, err)
	}
	compiler := jsonschema.NewCompiler()
	compiler.DefaultDraft(jsonschema.Draft2020)
	if err := compiler.AddResource(schemaURL, document); err != nil {
		return nil, fmt.Errorf("register %s: %w", SchemaFile, err)
	}
	schema, err := compiler.Compile(schemaURL)
	if err != nil {
		return nil, fmt.Errorf("compile %s: %w", SchemaFile, err)
	}
	return schema, nil
}

func Parse(schema *jsonschema.Schema, name string, data []byte) (Catalog, error) {
	instance, err := jsonschema.UnmarshalJSON(bytes.NewReader(data))
	if err != nil {
		return Catalog{}, fmt.Errorf("%s: %w", name, err)
	}
	if err := schema.Validate(instance); err != nil {
		return Catalog{}, fmt.Errorf("%s: %w", name, err)
	}
	return DecodeStrict(data)
}

func DecodeStrict(data []byte) (Catalog, error) {
	if key, repeated := repeatedMember(data); repeated {
		return Catalog{}, fmt.Errorf("member %q appears twice in one object", key)
	}
	decoder := json.NewDecoder(bytes.NewReader(data))
	decoder.DisallowUnknownFields()
	var catalog Catalog
	if err := decoder.Decode(&catalog); err != nil {
		return Catalog{}, err
	}
	if _, err := decoder.Token(); !errors.Is(err, io.EOF) {
		return Catalog{}, errors.New("data after the catalog object")
	}
	return catalog, nil
}

func repeatedMember(data []byte) (string, bool) {
	decoder := json.NewDecoder(bytes.NewReader(data))
	var walk func() (string, bool)
	walk = func() (string, bool) {
		token, err := decoder.Token()
		if err != nil {
			return "", false
		}
		delim, ok := token.(json.Delim)
		if !ok {
			return "", false
		}
		switch delim {
		case '{':
			seen := map[string]struct{}{}
			for decoder.More() {
				keyToken, err := decoder.Token()
				if err != nil {
					return "", false
				}
				key, ok := keyToken.(string)
				if !ok {
					return "", false
				}
				if _, repeated := seen[key]; repeated {
					return key, true
				}
				seen[key] = struct{}{}
				if nested, found := walk(); found {
					return nested, true
				}
			}
			if _, err := decoder.Token(); err != nil {
				return "", false
			}
		case '[':
			for decoder.More() {
				if nested, found := walk(); found {
					return nested, true
				}
			}
			if _, err := decoder.Token(); err != nil {
				return "", false
			}
		}
		return "", false
	}
	return walk()
}
