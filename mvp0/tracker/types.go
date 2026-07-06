package main

import "encoding/json"

// Msg = tracker <-> peer arasindaki tek tip mesaj zarfi (satir-sinirli JSON).
// Tracker yalniz KONTROL tasir: yayin kaydi, swarm uyeligi, peer tanistirma,
// katki istatistigi. MEDYA (shard) ASLA buradan gecmez.
type Msg struct {
	Type string `json:"type"`

	// hello / publish / watch
	Role    string `json:"role,omitempty"`    // viewer | broadcaster
	Channel string `json:"channel,omitempty"` // self-sovereign: yayinci Ed25519 pubkey slug'i
	PeerID  string `json:"peerId,omitempty"`  // peer'in kendi (efemeral) pubkey'i = kimlik
	NAT     string `json:"nat,omitempty"`     // cone | symmetric | cgnat | blocked (siniflandiriciden)
	UpTier  string `json:"upTier,omitempty"`  // leaf | relay | supernode

	// signal (ICE/SDP el sikisma relay'i)
	To   string          `json:"to,omitempty"`
	From string          `json:"from,omitempty"`
	Data json.RawMessage `json:"data,omitempty"`

	// stats (QoS teskini icin yumusak katki raporu)
	ServedShards int64 `json:"servedShards,omitempty"`

	// outbound
	SelfID     string      `json:"selfId,omitempty"`
	Stun       []string    `json:"stun,omitempty"`
	Turn       []string    `json:"turn,omitempty"`
	Candidates []Candidate `json:"candidates,omitempty"`
	Error      string      `json:"error,omitempty"`
}

// Candidate = izleyiciye onerilen aday parent (k hedefe karsi over-provision'lu).
type Candidate struct {
	PeerID string `json:"peerId"`
	NAT    string `json:"nat"`
	UpTier string `json:"upTier"`
	Hint   string `json:"hint"` // coordinator ipucu (or. lokasyon/oncelik)
}
