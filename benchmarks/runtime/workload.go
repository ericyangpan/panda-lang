package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"sort"
	"strconv"
	"strings"
)

type reading struct{ site, units int64 }
type event struct {
	City  string `json:"city"`
	Count int64  `json:"count"`
	Live  bool   `json:"live"`
}

func checked(err error) {
	if err != nil {
		panic(err)
	}
}

func advance(steps int64) int64 {
	state := int64(7)
	for ; steps > 0; steps-- {
		state = state * 48271 % 2147483647
	}
	return state
}

func summarize(size int64) int64 {
	var rows []reading
	for idx := int64(0); idx < size; idx++ {
		rows = append(rows, reading{idx % 257, idx * 37 % 1009})
	}
	snapshot := append([]reading(nil), rows...)
	rows[0] = reading{0, 91}
	totals := make(map[int64]int64)
	for _, row := range snapshot {
		before := totals[row.site]
		totals[row.site] = before + row.units
	}
	result := rows[0].units
	for key := range totals {
		result += totals[key] * (key + 1)
	}
	return result
}

func encodeBatch(values any, iterations int) {
	total := 0
	for i := 1; i < iterations; i++ {
		data, err := json.Marshal(values)
		checked(err)
		total += len(data)
	}
	if iterations > 1 {
		fmt.Println(total)
	}
	out, e := json.Marshal(values)
	checked(e)
	fmt.Println(string(out))
}

func main() {
	s, err := io.ReadAll(os.Stdin)
	checked(err)
	var mode string
	iterations := 1
	if len(os.Args) > 1 {
		mode = os.Args[1]
		iterations, err = strconv.Atoi(os.Args[2])
		checked(err)
	}
	switch {
	case mode == "decode":
		var sum int64
		for i := 0; i < iterations; i++ {
			var events []event
			checked(json.Unmarshal(s, &events))
			for _, item := range events {
				sum += int64(len(item.City)) + item.Count
				if item.Live {
					sum++
				}
			}
		}
		fmt.Println(sum)
	case mode == "encode":
		cities := [...]string{"Zürich", "北京", "A \"quoted\" city", "São Paulo", "Bogotá", "Lima\nNorte"}
		n, e := strconv.Atoi(string(s))
		checked(e)
		events := make([]event, n)
		for i := range events {
			events[i] = event{cities[i%len(cities)], int64(i) - 1, i%3 == 0}
		}
		encodeBatch(events, iterations)
	case mode == "encode-events":
		var events []event
		checked(json.Unmarshal(s, &events))
		encodeBatch(events, iterations)
	case mode == "integers":
		var values []int64
		checked(json.Unmarshal(s, &values))
		encodeBatch(values, iterations)
	case len(s) == 0:
		fmt.Println(0)
	case s[0] == '{':
		var groups map[string][]event
		checked(json.Unmarshal(s, &groups))
		out, e := json.Marshal(groups)
		checked(e)
		fmt.Println(string(out))
	case bytes.HasPrefix(s, []byte("[{")):
		var events []event
		checked(json.Unmarshal(s, &events))
		out, e := json.Marshal(events)
		checked(e)
		fmt.Println(string(out))
	case s[0] == '[':
		var numbers []int64
		checked(json.Unmarshal(s, &numbers))
		sort.SliceStable(numbers, func(i, j int) bool { return numbers[i] < numbers[j] })
		var result int64
		for i, n := range numbers {
			result += int64(i+1) * n
		}
		fmt.Println(result)
	case bytes.HasPrefix(s, []byte("words")):
		var result int64
		for i, word := range strings.Fields(string(s)) {
			result += int64(i+1) * int64(len(word))
		}
		fmt.Println(result)
	default:
		n, e := strconv.ParseInt(string(s), 10, 64)
		checked(e)
		if n < 0 {
			fmt.Println(advance(-n))
		} else {
			fmt.Println(summarize(n))
		}
	}
}
