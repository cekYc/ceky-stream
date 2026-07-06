package main

import (
	"sort"
	"sync"
)

// Peer = bagli bir node'un tracker tarafindaki kaydi.
type Peer struct {
	ID           string
	Role         string
	Channel      string
	NAT          string
	UpTier       string
	ServedShards int64

	mu     sync.Mutex
	send   chan []byte
	closed bool
}

func (p *Peer) trySend(b []byte) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.closed {
		return
	}
	select {
	case p.send <- b:
	default: // yavas tuketici: dusur (kontrol mesaji, kritik degil)
	}
}

func (p *Peer) close() {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.closed {
		return
	}
	p.closed = true
	close(p.send)
}

// Hub = swarm kaydi. MVP'de bellek-ici; uretimde Redis (efemeral uyelik).
type Hub struct {
	mu       sync.Mutex
	peers    map[string]*Peer
	channels map[string]map[string]*Peer // channel -> peerID -> Peer
	stun     []string
	turn     []string
}

func NewHub() *Hub {
	return &Hub{
		peers:    map[string]*Peer{},
		channels: map[string]map[string]*Peer{},
		stun:     []string{"stun:stun.l.google.com:19302"},
		turn:     []string{}, // edge TURN devreye girince doldurulur (hibrit)
	}
}

func (h *Hub) add(p *Peer) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.peers[p.ID] = p
	if p.Channel != "" {
		if h.channels[p.Channel] == nil {
			h.channels[p.Channel] = map[string]*Peer{}
		}
		h.channels[p.Channel][p.ID] = p
	}
}

func (h *Hub) remove(p *Peer) (channel string, peers []*Peer) {
	h.mu.Lock()
	defer h.mu.Unlock()
	delete(h.peers, p.ID)
	if m := h.channels[p.Channel]; m != nil {
		delete(m, p.ID)
		for _, q := range m {
			peers = append(peers, q)
		}
		if len(m) == 0 {
			delete(h.channels, p.Channel)
		}
	}
	return p.Channel, peers
}

func (h *Hub) get(id string) *Peer {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.peers[id]
}

// selectParents = katki/kapasite-bilincli aday parent secimi (QoS teskini, §4).
// Sira: broadcaster > supernode > relay > leaf; esit tier'da yuksek katki once.
// Bu basit Coordinator politikasinin MVP halidir; cesitlilik/lokasyon MVP-1.
func (h *Hub) selectParents(channel, exclude string, want int) []Candidate {
	h.mu.Lock()
	defer h.mu.Unlock()
	m := h.channels[channel]
	if m == nil {
		return nil
	}
	var list []*Peer
	for id, p := range m {
		if id == exclude {
			continue
		}
		list = append(list, p)
	}
	rank := func(p *Peer) int {
		if p.Role == "broadcaster" {
			return 4
		}
		switch p.UpTier {
		case "supernode":
			return 3
		case "relay":
			return 2
		default:
			return 1
		}
	}
	sort.Slice(list, func(i, j int) bool {
		ri, rj := rank(list[i]), rank(list[j])
		if ri != rj {
			return ri > rj
		}
		return list[i].ServedShards > list[j].ServedShards
	})
	var out []Candidate
	for _, p := range list {
		if len(out) >= want {
			break
		}
		out = append(out, Candidate{PeerID: p.ID, NAT: p.NAT, UpTier: p.UpTier, Hint: "tier"})
	}
	return out
}
