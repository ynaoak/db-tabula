CREATE TABLE global_events (
    id INT IDENTITY(1,1) NOT NULL,
    name NVARCHAR(200) NOT NULL,
    starts_at DATETIMEOFFSET(7) NOT NULL,
    ends_at DATETIMEOFFSET(7),
    CONSTRAINT pk_global_events PRIMARY KEY (id)
);
