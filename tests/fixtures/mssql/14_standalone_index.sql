CREATE TABLE logs (
    id BIGINT IDENTITY(1,1) NOT NULL,
    user_id INT NOT NULL,
    action NVARCHAR(100) NOT NULL,
    created_at DATETIME2(7) NOT NULL DEFAULT GETUTCDATE(),
    CONSTRAINT pk_logs PRIMARY KEY (id)
);

CREATE INDEX idx_logs_user ON logs (user_id);
CREATE INDEX idx_logs_created ON logs (created_at);
