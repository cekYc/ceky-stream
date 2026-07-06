package main

import (
	"bufio"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"log"
	"net"
)

// k=6..8 hedef parent'a karsi over-provision (yedek adaylar repair icin).
const ParentFanoutCandidates = 12

func newID() string {
	b := make([]byte, 8)
	_, _ = rand.Read(b)
	return hex.EncodeToString(b)
}

func main() {
	hub := NewHub()
	ln, err := net.Listen("tcp", ":7000")
	if err != nil {
		log.Fatal(err)
	}
	log.Println("tracker dinliyor :7000 — satir-sinirli JSON (WebSocket adapteri MVP-1)")
	for {
		c, err := ln.Accept()
		if err != nil {
			continue
		}
		go handle(hub, c)
	}
}

func handle(hub *Hub, conn net.Conn) {
	defer conn.Close()
	p := &Peer{ID: newID(), send: make(chan []byte, 64)}

	// yazar goroutine: send kanalini drenajla
	go func() {
		w := bufio.NewWriter(conn)
		for b := range p.send {
			_, _ = w.Write(b)
			_ = w.WriteByte('\n')
			_ = w.Flush()
		}
	}()
	write := func(m Msg) { b, _ := json.Marshal(m); p.trySend(b) }

	sc := bufio.NewScanner(conn)
	sc.Buffer(make([]byte, 0, 64*1024), 1<<20)
	registered := false

	for sc.Scan() {
		var m Msg
		if err := json.Unmarshal(sc.Bytes(), &m); err != nil {
			write(Msg{Type: "error", Error: "bad json"})
			continue
		}
		switch m.Type {
		case "hello", "publish", "watch":
			if !registered {
				p.Role, p.Channel, p.NAT, p.UpTier = m.Role, m.Channel, m.NAT, m.UpTier
				if m.PeerID != "" {
					p.ID = m.PeerID // self-sovereign: peer kendi pubkey'ini kimlik yapar
				}
				hub.add(p)
				registered = true
				write(Msg{Type: "welcome", SelfID: p.ID, Stun: hub.stun, Turn: hub.turn})
			}
			if m.Type == "watch" {
				cand := hub.selectParents(m.Channel, p.ID, ParentFanoutCandidates)
				write(Msg{Type: "parents", Channel: m.Channel, Candidates: cand})
			}
		case "signal": // ICE/SDP el sikismasini hedef peer'a relay et (medya degil)
			if dst := hub.get(m.To); dst != nil {
				b, _ := json.Marshal(Msg{Type: "signal", From: p.ID, Data: m.Data})
				dst.trySend(b)
			}
		case "stats":
			p.ServedShards = m.ServedShards
		case "bye":
			goto done
		}
	}
done:
	p.close()
	ch, peers := hub.remove(p)
	if ch != "" {
		b, _ := json.Marshal(Msg{Type: "peer-left", PeerID: p.ID})
		for _, q := range peers {
			q.trySend(b)
		}
	}
}
