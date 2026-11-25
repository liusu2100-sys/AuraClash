//go:build !android && !linux

package aura

import "errors"

func ServeVPN(string) error { return errors.New("这个系统不支持") }
