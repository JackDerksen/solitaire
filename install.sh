#!/bin/bash

set -e
echo "Building Solitaire..."
cargo build --release

# Create ~/.local/bin if it doesn't exist
mkdir -p ~/.local/bin

# Copy the binary over to local bin
cp target/release/solitaire ~/.local/bin/
echo "✓ Installation complete!"
