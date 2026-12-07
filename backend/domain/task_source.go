package domain

// TaskSource is a snapshot of external task context, not a user instruction.
type TaskSource struct {
	URL         string `json:"url"`
	Title       string `json:"title"`
	Description string `json:"description"`
}
