CREATE TABLE audit (
    id INT IDENTITY(1,1) NOT NULL,
    created_at DATETIME2(7) NOT NULL DEFAULT GETUTCDATE(),
    updated_at DATETIME2(7),
    event_date DATE NOT NULL,
    event_time TIME(7),
    CONSTRAINT pk_audit PRIMARY KEY (id)
);
